// Onglet Timing sur le pont (vrai moteur, corpus généré), à 1366 × 768 et 1920 × 1080, dans les deux thèmes :
// graphes, défauts, zoom commun, états. `MA_SHOTS_DIR` : y poser les captures.
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { startTestHttpServer } from "./http-server";

bridgePerFile();

/** Octets par seconde servis au parcours par URL. */
const URL_RATE = 400_000;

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

/** Passe des buffers finie : ses bandes sont tracées, et plus rien n'est en cours. */
async function buffersDone(page: Page): Promise<void> {
  await expect(page.getByTestId("timing-panel-buffer").locator('.tm-canvas[data-ready="true"]').first()).toBeVisible({ timeout: 60_000 });
  await expect(page.getByTestId("timing-buffers")).toHaveCount(0, { timeout: 60_000 });
  await expect(page.getByTestId("status-job-buffers")).toHaveCount(0);
  await expect(page.getByTestId("timing-fill")).toContainText(" à ");
}

/** Hauteur de chaque bande, et ce qui en sort ou la recouvre. */
const bandHeights = (page: Page): Promise<number[]> =>
  page.locator(".tm-band").evaluateAll((list) => {
    const body = list[0]?.closest(".tm-body")?.getBoundingClientRect();
    return list.map((el) => {
      const r = el.getBoundingClientRect();
      const plot = el.querySelector(".u-over")?.getBoundingClientRect();
      if (body === undefined || plot === undefined || r.top < body.top - 1 || r.bottom > body.bottom + 1 || plot.bottom > r.bottom + 1) return 0;
      return Math.round(r.height);
    });
  });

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
  const [at, graph] = [await mark.boundingBox(), await page.getByTestId("timing-panel-drift").locator(".tm-canvas .u-over").boundingBox()];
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
      // Du défaut à son graphe : la fenêtre se resserre, l'image ne change pas.
      const chosen = page.locator('[data-testid="timing-defect"][data-chosen="true"]');
      const status = async (): Promise<string> => plain(await page.getByTestId("timing-status").textContent());
      const at = await status();
      await chosen.getByTestId("timing-graph").click();
      await expect(page.getByTestId("timing-zoom-all")).not.toHaveText("tout le fichier");
      expect(await status()).toBe(at);
      // Puis à l'image : la pire de l'épisode, donc jamais avant son début.
      const start = plain(await chosen.locator(".tm-defect-title .mono").first().textContent());
      expect(start).toMatch(/^00:/);
      await chosen.getByTestId("timing-picture").click();
      await expect.poll(status).toMatch(/^00:.*marge/);
      await expect.poll(async () => (await status()).slice(0, start.length) >= start).toBe(true);
      await expect(page.getByTestId("timing-zoom-all")).not.toHaveText("tout le fichier");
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
      const over = page.getByTestId("timing-panel-drift").locator(".tm-canvas .u-over");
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
      await expect(page.getByTestId("timing-mark").first()).toBeVisible({ timeout: 60_000 });
      await expect(page.locator('[data-testid="timing-view"] .led[data-state="ok"]')).toHaveCount(0);
      await shot(page, `clean-${size}`);
    });

    test("the three buffers of a transport stream keep their room, their size and their pictures", async ({ app }) => {
      covers("UI.TIMING.03");
      const { page } = app;
      await app.openFile("ts_cbr25.ts");
      await openTab(page);
      await buffersDone(page);
      await page.getByTestId("timing-model").selectOption("tstd");
      await expect(page.locator(".tm-band")).toHaveCount(3);
      const heights = await bandHeights(page);
      expect(Math.min(...heights), String(heights)).toBeGreaterThanOrEqual(40);
      expect(await overflowing(page)).toEqual([]);
      for (const name of ["dark", "light"] as const) {
        await theme(page, name);
        await shot(page, `buffers-${size}-${name}`);
      }
      await page.getByRole("radio", { name: "%" }).click();
      await expect.poll(async () => plain(await page.getByTestId("timing-fill").textContent())).toMatch(/^EB \d+ % à \d+ %/);
      await shot(page, `buffers-${size}-pct`);
      // Une seconde au plus : le numéro et le type de chaque image, et un clic y va.
      for (let i = 0; i < 12 && (await page.getByTestId("timing-fine-picture").count()) === 0; i++) {
        await page.getByTestId("timing-zoom-in").click();
        await page.waitForTimeout(400);
      }
      const picture = page.getByTestId("timing-fine-picture").first();
      await expect(picture).toHaveText(/^[\d\s]+[IPB]$/);
      expect(Math.min(...(await bandHeights(page)))).toBeGreaterThanOrEqual(40);
      await picture.click();
      await expect.poll(async () => plain(await page.getByTestId("timing-status").textContent())).toMatch(/EB \d+.* %/);
      await shot(page, `buffers-${size}-fine`);
      expect(await overflowing(page)).toEqual([]);
    });

    test("a declared buffer at fault shows where, by colour and shape", async ({ app }) => {
      covers("UI.TIMING.03");
      const { page } = app;
      await app.openFile("mpeg2_576i_closed.ts");
      await openTab(page);
      await buffersDone(page);
      await expect(page.locator('[data-testid="timing-mark"] .led[data-state="err"]').first()).toBeVisible();
      await expect(page.getByTestId("timing-panel-buffer").locator(".tm-head .led")).toHaveAttribute("data-state", "err");
      await shot(page, `mpeg2-${size}`);
      await page.getByTestId("timing-model").selectOption("vbv");
      await expect(page.getByTestId("timing-band-vbv")).toBeVisible();
      await expect(page.getByTestId("timing-fill")).toContainText("VBV");
      await shot(page, `mpeg2-${size}-vbv`);
      expect(await overflowing(page)).toEqual([]);
    });

    test("an estimated buffer says so, even maximised, and never reads as an error", async ({ app }) => {
      covers("UI.TIMING.04");
      const { page } = app;
      await app.openFile("mp4_h264_aac.mp4");
      await openTab(page);
      await buffersDone(page);
      const panel = page.getByTestId("timing-panel-buffer");
      await expect(page.getByTestId("timing-estimate")).toContainText("Hypothèses");
      await shot(page, `estimate-${size}`);
      await page.getByTestId("timing-max-buffer").click();
      await expect(page.getByTestId("timing-estimate")).toBeInViewport();
      await expect(page.getByTestId("timing-fill")).toContainText("estimé");
      await expect(panel.locator('.led[data-state="err"], .led[data-state="ok"]')).toHaveCount(0);
      for (const name of ["dark", "light"] as const) {
        await theme(page, name);
        await shot(page, `estimate-${size}-max-${name}`);
      }
      expect(await overflowing(page)).toEqual([]);
    });

    test("cancel_visible_with_long_url", async ({ app }) => {
      covers("BUF.PASS.01");
      test.setTimeout(120_000);
      const { page } = app;
      const dir = mkdtempSync(join(tmpdir(), "ma-timing-url-"));
      const name = `${"canal-de-demonstration-".repeat(6)}1080p.ts`;
      copyFileSync(corpusFile("ts_drift_660.ts"), join(dir, name));
      // Débit bridé : les tâches durent le temps de regarder.
      const server = await startTestHttpServer(dir, [`/*=rate:${URL_RATE}`]);
      try {
        const marker = page.getByTestId("session");
        const before = (await marker.getAttribute("data-session")) ?? "";
        await page.keyboard.press("Control+u");
        await page.getByTestId("open-url-field").fill(server.url(name));
        await page.getByTestId("open-url-field").press("Enter");
        await expect.poll(async () => (await marker.getAttribute("data-session")) ?? "", { timeout: 60_000 }).not.toBe(before);
        await expect(marker).toHaveAttribute("data-state", "ready", { timeout: 60_000 });
        // Seul un nom d'hôte de la machine est joignable : son texte est allongé sur place, comme celui d'un CDN.
        await page.locator(".sb-host-name").evaluate((el) => {
          el.textContent = "origin-7f3a-live-eu-west-3.edge.canal-de-demonstration.distribution-secondaire.region-ouest.cdn.example.com:8443";
        });
        await page.getByRole("tablist", { name: "Vues d’analyse" }).getByRole("tab", { name: "Timing" }).click();
        const cancel = page.locator(".sb-job").getByRole("button", { name: "Annuler" });
        await expect(cancel.first()).toBeVisible({ timeout: 60_000 });
        const cut = await cancel.evaluateAll((list) =>
          list.flatMap((b) => {
            const r = b.getBoundingClientRect();
            const hit = document.elementFromPoint(r.right - 3, r.top + r.height / 2);
            const group = b.closest(".sb-job")?.getBoundingClientRect();
            return hit === b && group !== undefined && r.right <= group.right + 1 && r.right <= window.innerWidth ? [] : [`${r.left} à ${r.right}, groupe jusqu'à ${group?.right}`];
          }),
        );
        await shot(page, `long-url-${size}`);
        expect(cut).toEqual([]);
        await cancel.first().click();
      } finally {
        await server.stop();
        rmSync(dir, { recursive: true, force: true });
      }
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

for (const [width, height] of [
  [1366, 768],
  [1920, 1080],
] as const) {
  test(`report, picture data, settings and export lead to timing and back at ${width}`, async ({ app }) => {
    covers("UI.TIMING.07", "UI.TIMING.08", "RPT.HINT.01", "EXP.TIMING.01");
    const { page } = app;
    await page.setViewportSize({ width, height });
    const dir = mkdtempSync(join(tmpdir(), "ma-timing-export-"));
    try {
      await app.openFile("ts_drift_660.ts");
      await openTab(page);
      await buffersDone(page);
      // Rapport : la sous-famille, la piste du message choisi, puis l'onglet sur son défaut.
      await page.getByRole("tablist", { name: "Vues d’analyse" }).getByRole("tab", { name: "Vidéo" }).click();
      if (await page.getByTestId("rail-report").isVisible()) {
        // Replié : le raccourci de son export le montre d'abord, sans dialogue caché.
        await page.keyboard.press("Control+Shift+R");
        await expect(page.getByTestId("panel-report")).toBeVisible();
        await expect(page.getByTestId("export-dialog")).toHaveCount(0);
      }
      await page.getByTestId("report-group").uncheck();
      await page.getByTestId("report-family").selectOption("video");
      await page.getByTestId("report-subfamily-menu").click();
      await page.getByTestId("report-subfamily-list").getByRole("checkbox", { name: /^Toutes/ }).uncheck();
      await page.getByTestId("report-subfamily-list").getByRole("checkbox", { name: /^Timing/ }).check();
      await page.keyboard.press("Escape");
      const row = page.getByTestId("report-row").first();
      await expect(row).toContainText("Timing");
      await row.click();
      const detail = page.getByTestId("report-detail");
      await expect(detail).toContainText("Piste possible");
      await expect(detail).toBeInViewport({ ratio: 1 });
      // Rien ne le recouvre, ni ligne ni bouton coupé.
      const boxes = await Promise.all([row, detail, detail.getByTestId("report-see-timing")].map((l) => l.boundingBox()));
      const [r, d, b] = boxes;
      if (r == null || d == null || b == null) throw new Error("détail absent");
      expect(d.y).toBeGreaterThanOrEqual(r.y + r.height - 1);
      expect(b.y + b.height).toBeLessThanOrEqual(d.y + d.height + 1);
      const second = page.getByTestId("report-row").nth(1);
      const next = (await second.count()) === 0 ? null : await second.boundingBox();
      if (next !== null) expect(next.y).toBeGreaterThanOrEqual(d.y + d.height - 1);
      await shot(page, `report-detail-${width}`);
      // Double-clic : l'image du message, que le panneau Données détaille.
      await row.dblclick();
      await detail.getByTestId("report-see-timing").click();
      await expect(page.getByTestId("timing-view")).toBeVisible();
      await expect(page.getByTestId("timing-position")).toContainText("1 / 1");
      // Panneau Données : l'image du message, en 90 kHz.
      const rail = page.getByTestId("rail-data");
      if (await rail.isVisible()) await rail.getByRole("button").first().click();
      await page.getByTestId("panel-data").getByRole("tab", { name: /Transport/ }).click();
      const group = page.getByTestId("data-group-timing");
      await expect(group.locator('[data-key="data-timing-dts"]')).toContainText(" s");
      await expect(group.locator('[data-key="data-timing-delay"]')).toContainText("ms");
      // Une valeur trop longue passe à la ligne, jamais au milieu d'un nombre.
      const cut = await group.getByTestId("kv-text").evaluateAll((all) =>
        all.flatMap((e) => {
          const text = e.firstChild;
          if (text === null) return [];
          return [...(text.textContent ?? "").matchAll(/\d[\d\s.,]*\d/gu)].flatMap((m) => {
            const range = document.createRange();
            range.setStart(text, m.index);
            range.setEnd(text, m.index + m[0].length);
            const lines = new Set([...range.getClientRects()].map((r) => Math.round(r.top)));
            return lines.size > 1 ? [m[0]] : [];
          });
        }),
      );
      expect(cut).toEqual([]);
      await group.scrollIntoViewIfNeeded();
      await shot(page, `data-timing-${width}`);
      // Export de l'onglet : une ligne par image.
      await page.getByTestId("toolbar-export").click();
      await page.getByRole("menuitem", { name: /Timing/ }).click();
      await page.getByTestId("export-format-csv").check();
      const path = join(dir, "timing.csv");
      await page.getByTestId("export-path").fill(path);
      await shot(page, `export-timing-${width}`);
      await page.getByTestId("export-start").click();
      await expect(page.getByTestId("export-dialog")).toHaveAttribute("data-state", "done", { timeout: 30_000 });
      const lines = readFileSync(path, "utf8").trimEnd().split("\n");
      expect(lines[0]).toMatch(/^decode_index,picture_type,arrival_ms,dts_ms,pts_ms,margin_ms/);
      expect(lines.length).toBeGreaterThan(10);
      await page.getByTestId("export-dialog").getByRole("button", { name: "Fermer" }).click();
      // Réglages : la section de l'onglet ; le trait du seuil suit sans rien relire.
      await page.keyboard.press("Control+,");
      const box = page.getByRole("tabpanel", { name: "Timing et buffers" });
      await expect(box).toBeVisible();
      await shot(page, `settings-timing-${width}`);
      await box.getByRole("textbox").fill("0");
      await page.getByRole("button", { name: "OK" }).click();
      await expect(page.getByTestId("timing-threshold")).toHaveCount(0);
      await page.keyboard.press("Control+,");
      await box.getByRole("textbox").fill("40");
      await page.getByRole("button", { name: "OK" }).click();
      await expect(page.getByTestId("timing-threshold")).toContainText("40");
      await expect(page.getByTestId("status-job-buffers")).toHaveCount(0);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
}

test("a raw video stream has nothing to measure and says why", async ({ app }) => {
  covers("UI.TIMING.06");
  const { page } = app;
  await app.openFile("es_h264.h264");
  await page.getByRole("tablist", { name: "Vues d’analyse" }).getByRole("tab", { name: "Timing" }).click();
  await expect(page.getByTestId("timing-na")).toHaveCount(3, { timeout: 60_000 });
  // Ses buffers, eux, se simulent : une estimation, dite telle.
  await buffersDone(page);
  await expect(page.getByTestId("timing-estimate")).toBeVisible();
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
