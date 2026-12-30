// Images perdues et dégradées sur le pont (M8f-bis) : une capture du corpus amputée ici même (elle
// commence au milieu d'une image, et l'image 50 est perdue entière), lue par le vrai moteur. Puis tous
// les libellés de la case, posés dans les réponses de `frames_window` : ils tiennent dans la carte la plus
// étroite, dans les deux thèmes et les deux langues.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { FrameItem, LostPicture } from "@contract";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test as bridgeTest } from "./fixtures";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n[video]\nhw_decode = "off"\n' });

const PACKET = 188;
const VIDEO_PID = 0x100;
const LABELS: readonly LostPicture[] = [
  { why: "slice_start", count: { type: "one" }, packets_min: 1 },
  { why: "capture_start", count: { type: "one" } },
  { why: "nothing", count: { type: "one" }, packets_min: 15 },
  { why: "nothing", count: { type: "about", pictures: 100_000 } },
  { why: "nothing", count: { type: "unknown", why: "clock_break" } },
  { why: "before_pmt", count: { type: "one" } },
];

/** Images dont `lost` est remplacé dans les réponses du moteur ; `null` : réponses telles quelles. */
const forced: { on: boolean } = { on: false };
function withLabels(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(withLabels);
  if (typeof v !== "object" || v === null) return v;
  const o = v as Record<string, unknown>;
  if ("pres_idx" in o && "param_sets" in o && "decodable" in o) {
    const lost = LABELS[Number(o["pres_idx"]) - 60];
    if (lost === undefined) return o;
    // Étiquettes les plus nombreuses sous le libellé.
    const over: Partial<FrameItem> = { lost, picture: "UNKNOWN", decodable: false, damaged: true, param_sets: ["vps", "sps", "pps", "sei"] };
    return { ...o, ...over };
  }
  return Object.fromEntries(Object.entries(o).map(([k, x]) => [k, withLabels(x)]));
}

const test = bridgeTest.extend({
  page: async ({ page }, provide) => {
    await page.routeWebSocket(/.*/, (ws) => {
      const server = ws.connectToServer();
      ws.onMessage((m) => server.send(m));
      server.onMessage((m) => ws.send(forced.on ? JSON.stringify(withLabels(JSON.parse(String(m)))) : m));
    });
    await provide(page);
  },
});

let dir = "";
let cut = "";
test.beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "ma-lost-e2e-"));
  cut = join(dir, "capture.ts");
  writeFileSync(cut, amputated(readFileSync(corpusFile("h264_720p_nob.ts"))));
});
test.afterAll(() => rmSync(dir, { recursive: true, force: true }));
test.beforeEach(() => {
  forced.on = false;
});

/** Flux commencé au milieu de l'image 5 (PAT et PMT remises devant), sans aucun paquet de l'image 55. */
function amputated(ts: Buffer): Buffer {
  const packets = Array.from({ length: ts.length / PACKET }, (_, i) => ts.subarray(i * PACKET, (i + 1) * PACKET));
  const pid = (p: Buffer): number => ((p[1] ?? 0) & 0x1f) * 256 + (p[2] ?? 0);
  const video = packets.flatMap((p, i) => (pid(p) === VIDEO_PID ? [i] : []));
  // Un PES par image, sans image B : ordre du fichier = ordre de présentation.
  const starts = video.filter((i) => ((packets[i]?.[1] ?? 0) & 0x40) !== 0);
  const own = (n: number): number[] => video.filter((i) => i >= (starts[n] ?? 0) && i < (starts[n + 1] ?? packets.length));
  const head = own(5);
  const from = head[Math.floor(head.length / 2)] ?? 0;
  const gone = new Set(own(55));
  expect(gone.size).toBeGreaterThan(0);
  const rest = packets.filter((_, i) => i >= from && !gone.has(i));
  // Compteur recalé sur la table suivante : la coupe ne doit pas passer pour une perte.
  const tables = [0, pmtPid(packets.find((p) => pid(p) === 0))].map((id) => {
    const [table, next] = [packets.find((p) => pid(p) === id), rest.find((p) => pid(p) === id)];
    if (table === undefined || next === undefined) throw new Error(`table du PID ${id} absente`);
    const copy = Buffer.from(table);
    copy[3] = ((copy[3] ?? 0) & 0xf0) | (((next[3] ?? 0) + 15) & 0x0f);
    return copy;
  });
  return Buffer.concat([...tables, ...rest]);
}

/** PID de la PMT du premier programme d'une PAT en un paquet. */
function pmtPid(pat: Buffer | undefined): number {
  if (pat === undefined) throw new Error("PAT absente");
  const at = 5 + (pat[4] ?? 0) + 8;
  for (let i = at; ; i += 4) {
    if ((pat[i] ?? 0) * 256 + (pat[i + 1] ?? 0) !== 0) return ((pat[i + 2] ?? 0) & 0x1f) * 256 + (pat[i + 3] ?? 0);
  }
}

const card = (page: Page, pres: number): Locator => page.locator(`[data-testid="thumb"][data-pres="${pres}"]`);
async function goto(page: Page, value: number): Promise<void> {
  await page.getByTestId("goto-input").fill(String(value));
  await page.getByTestId("goto-input").press("Enter");
  await expect(card(page, value)).toHaveAttribute("aria-selected", "true");
}

test("a cut capture shows its lost and degraded pictures", async ({ app }) => {
  covers("LOST.UI.01", "LOST.UI.02");
  const { page } = app;
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(cut);
  // Tête de capture : case, puis détail dans la vue et dans le panneau.
  await goto(page, 0);
  await expect(card(page, 0).getByTestId("thumb-lost")).toHaveText("Tronquée au début du fichier");
  await expect(page.getByTestId("video-stage")).toContainText("Tronquée au début du fichier");
  await expect(page.getByTestId("video-stage")).toContainText("PTS inconnu");
  // Le détail tient dans la scène, boutons compris.
  const stage = await page.getByTestId("video-stage").boundingBox();
  for (const l of await page.getByTestId("video-stage").locator(".empty-state > *").all()) {
    const b = await l.boundingBox();
    if (stage === null || b === null) throw new Error("élément sans boîte");
    expect(b.y).toBeGreaterThanOrEqual(stage.y);
    expect(b.y + b.height).toBeLessThanOrEqual(stage.y + stage.height);
  }

  // Image 50 (55 du fichier d'origine) perdue entière : une case, et les suivantes dégradées sans survol.
  await goto(page, 50);
  await expect(card(page, 50).getByTestId("thumb-lost")).toHaveText("Perdue");
  // La 49 touche la perte, et a pu y laisser sa fin ; la 48 est saine.
  await expect(card(page, 48).getByTestId("thumb-degraded")).toHaveCount(0);
  await expect(card(page, 51).getByTestId("thumb-degraded")).toHaveText("Dégradée");
  await expect(page.getByTestId("video-stage").locator(".empty-state-title")).toHaveText("Perdue");
  await expect(page.getByTestId("video-stage")).toContainText("(estimé)");
  // Panneau Données : le moteur refuse `frame_data` d'une image sans octet ; ce n'est pas une erreur.
  await page.keyboard.press("Control+3");
  const panel = page.getByTestId("data-panel");
  await expect(panel.getByTestId("data-group-lost")).toContainText("Perdue");
  await expect(panel.locator('[data-key="data-type"]')).toContainText("type inconnu");
  await expect(panel.locator('[data-key="data-frames"]')).toContainText("au début non lu");
  await expect(panel.getByRole("alert")).toHaveCount(0);
  await page.keyboard.press("Control+3");
  // Clavier : de la case perdue à la suivante, et retour.
  await card(page, 50).focus();
  await page.keyboard.press("ArrowRight");
  await expect(card(page, 51)).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ArrowLeft");
  await expect(card(page, 50)).toHaveAttribute("aria-selected", "true");
  await expect(card(page, 50)).toBeFocused();
});

/** Le dialogue `box` tient dans la fenêtre, sans texte qui en sorte ni bouton passé à la ligne. */
async function fits(page: Page, box: Locator): Promise<void> {
  const b = await box.boundingBox();
  const size = page.viewportSize();
  if (b === null || size === null) throw new Error("dialogue sans boîte");
  expect(b.y).toBeGreaterThanOrEqual(0);
  expect(b.y + b.height).toBeLessThanOrEqual(size.height);
  expect(await box.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  const tops = await box.locator(".button").evaluateAll((all) => all.map((el) => Math.round(el.getBoundingClientRect().top)));
  expect(new Set(tops).size).toBe(1);
}

test("the lost picture is exported as a diagnostic, without the name of the file", async ({ app }) => {
  covers("DIAG.EXPORT.01", "DIAG.PRIV.01");
  const { page } = app;
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(cut);
  await goto(page, 50);
  await expect(card(page, 50).getByTestId("thumb-lost")).toHaveText("Perdue");
  const dialog = page.getByTestId("export-dialog");
  for (const [n, name] of ["diagnostic.txt", "diagnostic-2.txt"].entries()) {
    await page.getByRole("button", { name: n === 0 ? "Fichier" : "Aide", exact: true }).click();
    await page.getByRole("menuitem", { name: "Exporter un diagnostic…" }).click();
    await expect(dialog.getByTestId("export-scope")).toContainText("Image 50 : les paquets TS autour de sa position");
    await expect(dialog.getByTestId("export-path")).toHaveValue(join(dir, name));
    await fits(page, dialog);
    await dialog.getByTestId("export-start").click();
    await expect(dialog).toHaveAttribute("data-state", "done");
    await dialog.getByTestId("export-close").click();
    const text = readFileSync(join(dir, name), "utf8");
    expect(text).toContain("Diagnostic de Media Analyzer");
    expect(text).toContain("file=dossier-1/fichier-1");
    expect(text).toMatch(/^packet=0 /m);
    expect(text).toMatch(/picture=50 video=256 /);
    expect(text).not.toContain("capture.ts");
    expect(text).not.toContain(dir);
  }
});

test("a file that fails to open is exported from its error dialog", async ({ app }) => {
  covers("DIAG.EXPORT.01");
  const { page } = app;
  await page.setViewportSize({ width: 1366, height: 768 });
  const bad = join(dir, "sub");
  mkdirSync(bad);
  writeFileSync(join(bad, "notes.ts"), "Ceci est un texte, pas un flux de transport.\n".repeat(64));
  const failure = page.getByRole("alertdialog");
  // Les trois actions tiennent sur une ligne dans les deux langues ; le français reste pour la suite.
  for (const lang of ["en", "fr"]) {
    await page.locator(".sb-lang-button", { hasText: lang.toUpperCase() }).click();
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await page.getByTestId("toolbar-open").click();
    await page.getByTestId("open-path").fill(join(bad, "notes.ts"));
    await page.getByTestId("open-path").press("Enter");
    await expect(failure).toContainText(lang === "fr" ? "Format non pris en charge" : "Format not supported");
    await fits(page, failure);
    if (lang === "en") {
      await failure.getByRole("button", { name: "Export a diagnostic…" }).click();
      await fits(page, page.getByTestId("export-dialog"));
      await page.getByTestId("export-close").click();
      await failure.getByRole("button", { name: "Close" }).click();
    }
  }
  await failure.getByRole("button", { name: "Exporter un diagnostic…" }).click();
  const dialog = page.getByTestId("export-dialog");
  await expect(failure).toHaveCount(0);
  await expect(dialog.getByTestId("export-scope")).toContainText("Source non ouverte");
  await expect(dialog.getByTestId("export-path")).toHaveValue(join(bad, "diagnostic.txt"));
  await dialog.getByTestId("export-start").click();
  await expect(dialog).toHaveAttribute("data-state", "done");
  const text = readFileSync(join(bad, "diagnostic.txt"), "utf8");
  expect(text).toContain("state=failed");
  expect(text).not.toContain("notes");
  await page.keyboard.press("Escape");
  await expect(failure).toBeVisible();
  await failure.getByRole("button", { name: "Fermer" }).click();
  await expect(page.getByTestId("welcome")).toBeVisible();
});

/** Pose un voyant sur la case, comme si un message la visait. */
async function withLed(c: Locator): Promise<void> {
  await c.evaluate((el) => {
    if (el.querySelector(".thumb-led") !== null) return;
    const led = document.createElement("span");
    led.className = "thumb-led";
    led.innerHTML = '<svg width="11" height="11"></svg>';
    el.querySelector(".thumb-type")?.after(led);
    el.querySelector(".thumb-degraded")?.classList.add("beside-led");
  });
}

/** Fautes de mise en page d'une case : texte coupé, plus de deux lignes, ou posé sur un repère. */
function faults(c: Locator): Promise<string[]> {
  return c.evaluate((el) => {
    const out: string[] = [];
    const image = el.querySelector(".thumb-image")?.getBoundingClientRect();
    const text = el.querySelector<HTMLElement>(".thumb-lost-text, .thumb-degraded");
    if (image === undefined || text === null) return ["case sans libellé"];
    const said = text.textContent ?? "";
    const range = document.createRange();
    range.selectNodeContents(text);
    // Les mots, pas seulement leur boîte : un mot trop long en sort.
    for (const r of [text.getBoundingClientRect(), ...range.getClientRects()]) {
      if (r.left < image.left - 0.5 || r.right > image.right + 0.5 || r.top < image.top - 0.5 || r.bottom > image.bottom + 0.5) out.push(`${said} : coupé`);
    }
    const box = text.getBoundingClientRect();
    if (box.height > 24.5) out.push(`${said} : ${Math.round(box.height / 12)} lignes`);
    for (const m of el.querySelectorAll(".thumb-type, .thumb-led, .thumb-tag")) {
      const r = m.getBoundingClientRect();
      if (r.left < box.right - 0.5 && r.right > box.left + 0.5 && r.top < box.bottom - 0.5 && r.bottom > box.top + 0.5) out.push(`${said} : sur ${m.className}`);
    }
    return out;
  });
}

// 1314 px : cartes de 128 px, les plus étroites.
for (const width of [1314, 1366, 1920] as const) {
  for (const theme of ["dark", "light"] as const) {
    test(`every label fits its card at ${width} px, ${theme} theme`, async ({ app }) => {
      covers("LOST.UI.01", "LOST.UI.02");
      const { page } = app;
      await page.setViewportSize({ width, height: width === 1920 ? 1080 : 768 });
      await app.openPath(cut);
      forced.on = true;
      await goto(page, 62);
      for (const lang of ["fr", "en"] as const) {
        await page.locator(".sb-lang-button", { hasText: lang.toUpperCase() }).click();
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await page.evaluate((t) => {
          document.documentElement.dataset["theme"] = t;
        }, theme);
        await expect(card(page, 60).getByTestId("thumb-lost")).toHaveText(lang === "fr" ? "Début perdu" : "Start lost");
        // La 59 est dégradée par la perte de l'image 50 ; sans voyant, puis avec.
        const cards = Array.from({ length: LABELS.length + 1 }, (_, i) => card(page, 59 + i));
        for (const c of cards) expect(await faults(c)).toEqual([]);
        for (const c of cards) await withLed(c);
        for (const c of cards) expect(await faults(c)).toEqual([]);
      }
    });
  }
}
