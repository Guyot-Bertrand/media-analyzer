// Vue Syntaxe sur le pont (vrai moteur, corpus généré). Les valeurs attendues sont celles des
// critères (fixées en dur) ou relues dans le fichier du corpus par le test lui-même (types des NAL
// de la 1re access unit, taille du SPS), jamais recopiées des réponses du moteur.
import { readFileSync } from "node:fs";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { analysisProposed, bridgePerFile, corpusFile, expect, test } from "./fixtures";

// Contrôle de syntaxe lancé depuis la vue (jamais automatiquement) : le bouton est toujours là.
bridgePerFile({ settings: '[analysis]\nlaunch = "on_demand"\n' });

// Fenêtre haute : arbres entiers sans défilement (liste virtualisée).
test.use({ viewport: { width: 1920, height: 3200 } });

/** Espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const tree = (page: Page, pane: "params" | "au"): Locator => page.getByTestId(`syntax-tree-${pane}`);
const rows = (page: Page, pane: "params" | "au"): Locator => tree(page, pane).getByTestId("syntax-row");
/** Ligne d'élément `name` d'un volet. */
const row = (page: Page, pane: "params" | "au", name: string): Locator =>
  rows(page, pane).filter({ has: page.getByTestId("syntax-el").getByText(name, { exact: true }) }).first();
const cell = async (r: Locator, id: "val" | "len" | "off" | "int"): Promise<string> => plain(await r.getByTestId(`syntax-${id}`).textContent());
async function names(page: Page, pane: "params" | "au"): Promise<string[]> {
  return (await rows(page, pane).getByTestId("syntax-el").allTextContents()).map(plain);
}

async function openSyntax(page: Page): Promise<void> {
  await page.getByRole("tab", { name: "Syntaxe" }).click();
  await expect(page.getByTestId("syntax-view")).toBeVisible();
  await expect(rows(page, "au").first()).toBeVisible();
}

/** Unités NAL d'un flux : octets de chacune, entre deux codes de début (00 00 01). */
function nalUnits(data: Uint8Array): Uint8Array[] {
  const starts: number[] = [];
  for (let i = 0; i + 2 < data.length; i++) {
    if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1) starts.push(i + 3);
  }
  return starts.map((s, k) => {
    let end = k + 1 < starts.length ? (starts[k + 1] ?? data.length) - 3 : data.length;
    // Zéros avant le code de début suivant (zero_byte, trailing_zero_8bits) : hors de l'unité.
    while (end > s && data[end - 1] === 0) end--;
    return data.subarray(s, end);
  });
}

/** Octets d'émulation (03 de 00 00 03) d'une unité. */
function emulationBytes(nal: Uint8Array): number {
  let n = 0;
  for (let i = 2; i < nal.length; i++) {
    if (nal[i] === 3 && nal[i - 1] === 0 && nal[i - 2] === 0) n++;
  }
  return n;
}

/** Charge utile des paquets du PID `pid` d'un TS, de son 1er début de PES au suivant (en-tête PES retiré). */
function firstPes(ts: Uint8Array, pid: number): Uint8Array {
  const parts: Uint8Array[] = [];
  let started = false;
  for (let p = 0; p + 188 <= ts.length; p += 188) {
    const pkt = ts.subarray(p, p + 188);
    if (pkt[0] !== 0x47 || (((pkt[1] ?? 0) & 0x1f) << 8 | (pkt[2] ?? 0)) !== pid) continue;
    const pusi = ((pkt[1] ?? 0) & 0x40) !== 0;
    const afc = ((pkt[3] ?? 0) >> 4) & 3;
    let at = 4;
    if (afc === 2 || afc === 3) at += 1 + (pkt[4] ?? 0);
    if (afc === 1 || afc === 3) {
      let payload = pkt.subarray(at);
      if (pusi) {
        if (started) break;
        started = true;
        payload = payload.subarray(9 + (payload[8] ?? 0));
      }
      if (started) parts.push(payload);
    }
  }
  const out = new Uint8Array(parts.reduce((s, x) => s + x.length, 0));
  let o = 0;
  for (const x of parts) {
    out.set(x, o);
    o += x.length;
  }
  return out;
}

/** Noms des types de NAL HEVC (H.265, tableau 7-1) présents dans le corpus. */
const HEVC_NAL: Record<number, string> = {
  1: "TRAIL_R",
  19: "IDR_W_RADL",
  20: "IDR_N_LP",
  21: "CRA_NUT",
  32: "VPS_NUT",
  33: "SPS_NUT",
  34: "PPS_NUT",
  35: "AUD_NUT",
  39: "PREFIX_SEI_NUT",
  40: "SUFFIX_SEI_NUT",
};

test("hevc frame shows vps sps pps of its first slice and every nal in order", async ({ app }) => {
  covers("SYN.TREE.01");
  const { page } = app;
  await app.openFile("ts_ref.ts");
  await openSyntax(page);
  // Image courante : la 1re (déc. 0), dont l'AU est le 1er PES de la vidéo 0x0100.
  await expect(page.getByTestId("syntax-sub-au")).toContainText("(déc. 0)");
  // Un VPS, un SPS, un PPS d'identifiant 0 dans ts_ref (1re tranche : PPS 0 ⇒ SPS 0 ⇒ VPS 0).
  await expect.poll(() => names(page, "params")).toEqual(["VPS 0", "SPS 0", "PPS 0"]);
  const types = nalUnits(firstPes(readFileSync(corpusFile("ts_ref.ts")), 0x0100)).map((u) => ((u[0] ?? 0) >> 1) & 0x3f);
  expect(types.length).toBeGreaterThan(4);
  await expect.poll(() => names(page, "au")).toEqual(types.map((t) => `${HEVC_NAL[t] ?? "?"} (${t})`));
});

test("h264 sps columns and rbsp length sum", async ({ app }) => {
  covers("SYN.TREE.02");
  const { page } = app;
  await app.openFile("es_h264.h264");
  await analysisProposed(page);
  await openSyntax(page);
  await page.getByTestId("syntax-search").fill("profile_idc");
  const profile = row(page, "params", "profile_idc");
  await expect(profile).toHaveAttribute("data-match", "true");
  expect([await cell(profile, "val"), await cell(profile, "int"), await cell(profile, "len"), await cell(profile, "off")]).toEqual([
    "100",
    "High",
    "8",
    "8",
  ]);
  // Vue hexadécimale (octets de `syntax_bytes`) : l'octet de profile_idc vaut 100 (0x64).
  await profile.click();
  const selected = page.locator('[data-testid="hex-byte"][data-selected="true"]');
  await expect(selected).toHaveText(["64"]);

  // Somme des longueurs des feuilles du SPS = taille de son RBSP (unité hors octets d'émulation),
  // à l'octet près ; taille relue dans le fichier.
  const sps = nalUnits(readFileSync(corpusFile("es_h264.h264"))).find((u) => ((u[0] ?? 0) & 0x1f) === 7);
  if (sps === undefined) throw new Error("SPS absent de es_h264");
  const rbspBits = (sps.length - emulationBytes(sps)) * 8;
  await page.getByTestId("syntax-search").fill("");
  await page.getByTestId("syntax-expand").click();
  // PPS replié : seules les lignes du SPS restent sous lui.
  await row(page, "params", "PPS 0").click();
  await tree(page, "params").press("ArrowLeft");
  await expect(row(page, "params", "PPS 0")).toHaveAttribute("aria-expanded", "false");
  const leaves = tree(page, "params").locator('[data-testid="syntax-row"]:not([aria-expanded])');
  const keys = await leaves.evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset["key"] ?? ""));
  const lens = await leaves.getByTestId("syntax-len").allTextContents();
  const sum = lens
    .filter((_, i) => keys[i]?.startsWith("p0.") === true)
    .reduce((s, x) => s + Number(plain(x).replace(/ /g, "")), 0);
  expect(sum).toBeGreaterThan(rbspBits - 8);
  expect(sum).toBeLessThanOrEqual(rbspBits);

  // SPS High de niveau 4.0 du corpus : level_idc 40 (« 4.0 »).
  await app.openFile("h264_1080p_crop_top.ts");
  await openSyntax(page);
  await page.getByTestId("syntax-search").fill("level_idc");
  const level = row(page, "params", "level_idc");
  await expect(level).toHaveAttribute("data-match", "true");
  expect([await cell(row(page, "params", "profile_idc"), "int"), await cell(level, "val"), await cell(level, "int")]).toEqual([
    "High",
    "40",
    "4.0",
  ]);
});

test("forbidden sps value is shown in red with its rule", async ({ app }) => {
  covers("SYN.ERR.01");
  const { page } = app;
  await app.openFile("syn_sps_forbidden.h264");
  await analysisProposed(page);
  await openSyntax(page);
  await page.getByTestId("syntax-search").fill("bit_depth_luma_minus8");
  const r = row(page, "params", "bit_depth_luma_minus8");
  // Règle syn-h264-sps-bit-depth : erreur (gravité de la règle dans ma-h264, rules.rs), l'élément
  // prend la couleur des erreurs des jetons.
  await expect(r).toHaveAttribute("data-severity", "error");
  expect(await cell(r, "val")).toBe("7");
  const tip = plain(await r.getAttribute("data-tip"));
  expect(tip).toContain("H.264 §7.4.2.1.1");
  const token = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--err").trim());
  const color = await r.getByTestId("syntax-val").evaluate((e) => getComputedStyle(e).color);
  const probe = await page.evaluate((c) => {
    const d = document.createElement("span");
    d.style.color = c;
    document.body.append(d);
    const v = getComputedStyle(d).color;
    d.remove();
    return v;
  }, token);
  expect(color).toBe(probe);

  // Contrôle de syntaxe lancé depuis la vue : le rapport reçoit un message de famille « Syntaxe ».
  await page.getByTestId("syntax-check-run").click();
  await expect(page.getByTestId("syntax-check")).toHaveAttribute("data-state", "done", { timeout: 60_000 });
  await page.getByTestId("report-family").selectOption("syntax");
  await expect
    .poll(async () => (await page.getByTestId("report-description").allTextContents()).map(plain), { timeout: 30_000 })
    .toContain("SPS : profondeur de bits (moins 8) 7 au-delà de 6 (H.264 §7.4.2.1.1).");
});

test("reserved sps value is highlighted in the color of its rule with the rule and a syntax message", async ({ app }) => {
  covers("SYN.ERR.01");
  const { page } = app;
  await app.openFile("syn_sps_reserved.h264");
  await analysisProposed(page);
  await openSyntax(page);
  await page.getByTestId("syntax-search").fill("reserved_zero_2bits");
  const r = row(page, "params", "reserved_zero_2bits");
  // Règle syn-h264-sps-reserved-zero : avertissement (gravité de la règle dans ma-h264, rules.rs),
  // l'élément prend la couleur des avertissements des jetons.
  await expect(r).toHaveAttribute("data-severity", "warning");
  expect(await cell(r, "val")).toBe("3");
  expect(plain(await r.getAttribute("data-tip"))).toContain("SPS : reserved_zero_2bits vaut 3 au lieu de 0 (H.264 §7.4.2.1.1).");
  const token = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--warn").trim());
  const color = await r.getByTestId("syntax-val").evaluate((e) => getComputedStyle(e).color);
  const probe = await page.evaluate((c) => {
    const d = document.createElement("span");
    d.style.color = c;
    document.body.append(d);
    const v = getComputedStyle(d).color;
    d.remove();
    return v;
  }, token);
  expect(color).toBe(probe);

  // Contrôle de syntaxe lancé depuis la vue : le rapport reçoit un message de famille « Syntaxe ».
  await page.getByTestId("syntax-check-run").click();
  await expect(page.getByTestId("syntax-check")).toHaveAttribute("data-state", "done", { timeout: 60_000 });
  await page.getByTestId("report-family").selectOption("syntax");
  await expect
    .poll(async () => (await page.getByTestId("report-description").allTextContents()).map(plain), { timeout: 30_000 })
    .toContain("SPS : reserved_zero_2bits vaut 3 au lieu de 0 (H.264 §7.4.2.1.1).");
});
