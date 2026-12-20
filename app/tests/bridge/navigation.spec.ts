// Navigation sur le pont (vrai moteur, corpus généré) : vignettes, boutons, modes RAP et I,
// « Aller à », barre de position et ses repères, erreur suivante (F8), fichier coupé, tenue en
// 1366 × 768, et fichier tronqué ou modifié pendant la navigation (le moteur revalide le fichier
// toutes les 32 lectures d'AU et après une lecture en échec ; un saut lointain lit des blocs que
// son cache n'a pas encore). Les analyses sont lancées dès la fin de l'indexation
// (`analysis.launch = "always"`) pour les repères et F8 sur `tr_cc`.
import { copyFileSync, mkdtempSync, openSync, readSync, rmSync, statSync, truncateSync, writeSync, closeSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { manifestFile } from "./manifest";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n' });

/** Texte d'un élément, espaces insécables ramenées à l'espace simple. */
async function plain(l: Locator): Promise<string> {
  return ((await l.textContent()) ?? "").replace(/[\u00a0\u202f]/g, " ");
}

const thumbs = (page: Page): Locator => page.getByTestId("thumb");
const thumb = (page: Page, pres: number): Locator => page.locator(`[data-testid="thumb"][data-pres="${pres}"]`);
/** Image courante d'après la barre de position. */
const cursor = (page: Page): Locator => page.getByTestId("posbar-cursor");

async function goto(page: Page, value: string): Promise<void> {
  const input = page.getByTestId("goto-input");
  await input.fill(value);
  await input.press("Enter");
}

/** Couleur calculée d'un jeton du thème. */
function token(page: Page, name: string): Promise<string> {
  return page.evaluate((n) => {
    const probe = document.createElement("span");
    probe.style.backgroundColor = `var(${n})`;
    document.body.append(probe);
    const c = getComputedStyle(probe).backgroundColor;
    probe.remove();
    return c;
  }, name);
}

/** Images présentes dans la barre de vignettes (`data-pres`). */
function shownPres(page: Page): Promise<number[]> {
  return thumbs(page).evaluateAll((els) => els.map((e) => Number((e as HTMLElement).dataset["pres"])));
}

test("thumbnail indexes and tooltip match ts_ref", async ({ app }) => {
  covers("NAV.THUMB.01", "NAV.THUMB.02", "NAV.THUMB.03");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  // 1366 px : 7 vignettes, de l'image 0 à l'image 6 ; types et index de l'index du moteur
  // (GOP fermé de 50, 3 B : ordre de décodage I P B B B…).
  await expect(thumbs(page)).toHaveCount(7);
  const rows = await thumbs(page).evaluateAll((els) =>
    els.map((e) => {
      const d = (e as HTMLElement).dataset;
      return `${d["pres"]}:${d["dec"]}:${d["picture"]}`;
    }),
  );
  expect(rows).toEqual(["0:0:I", "1:3:B", "2:2:B", "3:4:B", "4:1:P", "5:7:B", "6:6:B"]);
  // Badge : IDR rouge, P vert, B bleu (couleurs des jetons).
  const badgeColour = (pres: number): Promise<string> =>
    thumb(page, pres).getByTestId("thumb-type").evaluate((el) => getComputedStyle(el).backgroundColor);
  await expect(thumb(page, 0).getByTestId("thumb-type")).toHaveText("IDR");
  expect(await badgeColour(0)).toBe(await token(page, "--type-i"));
  expect(await badgeColour(4)).toBe(await token(page, "--type-p"));
  expect(await badgeColour(1)).toBe(await token(page, "--type-b"));
  // Index affichés = ceux de l'image décodée par le moteur pour la vue.
  await thumb(page, 3).click();
  await expect(page.getByTestId("video-info")).toContainText("Déc. 4 · Prés. 3");
  expect(await plain(thumb(page, 3).getByTestId("thumb-dec"))).toBe("4");
  expect(await plain(thumb(page, 3).getByTestId("thumb-pres"))).toBe("p 3");
  // IDR de l'image 0 : VPS, SPS, PPS et SEI.
  await expect(thumb(page, 0).getByTestId("thumb-tag")).toHaveText(["VPS", "SPS", "PPS", "SEI"]);
  // Infobulle de l'image 0 : paquet du début du PES (564, n° 3) et PTS du flux (129 600).
  await thumb(page, 0).hover();
  const tip = page.getByRole("tooltip");
  await expect(tip).toBeVisible();
  const text = await plain(tip);
  expect(text).toContain("Position : 564 o");
  expect(text).toContain("Paquet n° 3");
  expect(text).toContain("PTS 129 600");
});

test("thumbnail bar shows seven thumbnails at 1366 by 768", async ({ app }) => {
  covers("UI.LAYOUT.03");
  await app.page.setViewportSize({ width: 1366, height: 768 });
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(thumbs(page)).toHaveCount(7);
  // Chaque vignette entière dans la fenêtre, son image dessinée.
  for (const t of await thumbs(page).all()) {
    const b = await t.boundingBox();
    if (b === null) throw new Error("vignette sans boîte");
    expect(b.x).toBeGreaterThanOrEqual(0);
    expect(b.x + b.width).toBeLessThanOrEqual(1366);
    expect(b.y + b.height).toBeLessThanOrEqual(768);
    await expect(t.locator("canvas")).toHaveAttribute("data-state", "ready");
  }
  const sizes = await page.evaluate(() => ({
    scroll: document.documentElement.scrollWidth,
    client: document.documentElement.clientWidth,
  }));
  expect(sizes.scroll).toBeLessThanOrEqual(sizes.client);
});

test("next and previous i frame and first last buttons on ts_ref", async ({ app }) => {
  covers("NAV.BTN.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  const at = async (pres: number): Promise<void> => {
    await expect(cursor(page)).toHaveAttribute("data-pres", String(pres));
    await expect(page.getByTestId("video-info")).toContainText(`Prés. ${pres}`);
  };
  const button = (id: string): Locator => page.getByTestId(`nav-${id}`);
  await at(0);
  // Depuis l'image 25 (GOP de 50 : I en 0 et 50).
  await goto(page, "25");
  await at(25);
  await button("next_intra").click();
  await at(50);
  await goto(page, "25");
  await at(25);
  await button("prev_intra").click();
  await at(0);
  // Sur la première image : « précédente » et « I précédente » inactives.
  await expect(button("prev")).toHaveAttribute("aria-disabled", "true");
  await expect(button("prev_intra")).toHaveAttribute("aria-disabled", "true");
  // Fin : dernière image décodable ; Début : première.
  await button("last").click();
  await at(99);
  await expect(button("next")).toHaveAttribute("aria-disabled", "true");
  // Sur la dernière image : plus d'image I après elle (question 14, 2026-12-20).
  await expect(button("next_intra")).toHaveAttribute("aria-disabled", "true");
  await button("first").click();
  await at(0);
});

test("rap and i modes filter thumbnails and stepping", async ({ app }) => {
  covers("NAV.MODE.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(thumbs(page)).toHaveCount(7);
  await page.getByRole("radio", { name: "RAP" }).click();
  await expect.poll(() => shownPres(page)).toEqual([0, 50]);
  for (const t of await thumbs(page).all()) await expect(t).not.toHaveAttribute("data-rap", "none");
  // Suivante et précédente sautent de RAP en RAP (focus hors du groupe des modes, dont les
  // flèches changent de mode).
  await page.getByTestId("view").focus();
  await expect(page.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("ArrowRight");
  await expect(cursor(page)).toHaveAttribute("data-pres", "50");
  await expect(page.getByTestId("nav-prev")).not.toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("ArrowLeft");
  await expect(cursor(page)).toHaveAttribute("data-pres", "0");
  await page.getByRole("radio", { name: "I seules" }).click();
  await expect.poll(() => shownPres(page)).toEqual([0, 50]);
  for (const t of await thumbs(page).all()) await expect(t).toHaveAttribute("data-picture", "I");

  // MPEG-2 à GOP ouvert : le mode RAP retient chaque image I, celles des GOP ouverts comprises.
  await app.openFile("mpeg2_576i_open.ts");
  await expect(thumbs(page)).toHaveCount(7);
  await page.getByRole("radio", { name: "I seules" }).click();
  await expect.poll(async () => (await shownPres(page))[1]).toBe(12);
  const intra = await shownPres(page);
  await page.getByRole("radio", { name: "RAP" }).click();
  await expect(page.getByRole("radio", { name: "RAP" })).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => shownPres(page)).toEqual(intra);
  for (const t of await thumbs(page).all()) {
    await expect(t).toHaveAttribute("data-picture", "I");
    await expect(t).toHaveAttribute("data-rap", "intra");
  }
  await expect(page.locator('[data-testid="thumb"][data-closed-gop="false"]').first()).toBeVisible();
});

/** Images de `h264_360p_intra_refresh` (manifeste) qui ouvrent un balayage : 0, puis toutes les `gop` images. */
function intraRefreshStarts(): number[] {
  const m = manifestFile("h264_360p_intra_refresh");
  const gop = Number(m.keys["gop"]);
  return Array.from({ length: Math.ceil(m.frames / gop) }, (_, k) => k * gop);
}

// Question 14 (2026-12-20) : `h264_360p_intra_refresh` (manifeste) n'a qu'une image I, la 1re ; ses
// points de reprise sont des P à SEI recovery point, toutes les `gop` images (0, 25, 50, 75).
test("i mode keeps only frame 0 of an intra refresh stream", async ({ app }) => {
  covers("NAV.MODE.01");
  expect(intraRefreshStarts()).toEqual([0, 25, 50, 75]);
  await app.openFile("h264_360p_intra_refresh.ts");
  const { page } = app;
  await expect(thumbs(page)).toHaveCount(7);
  await page.getByRole("radio", { name: "I seules" }).click();
  await expect(page.getByRole("radio", { name: "I seules" })).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => shownPres(page)).toEqual([0]);
  await expect(thumb(page, 0)).toHaveAttribute("data-picture", "I");
});

// DÉFAUT DU PRODUIT relevé par ce test (Tâche 9, 2026-12-20), laissé au coordinateur : le moteur ne
// fait un point de reprise (`RapKind::Recovery`) que d'une image I portant le SEI recovery point
// (`crates/ma-es/src/h264.rs`, `take`), pas d'une P de rafraîchissement progressif : en mode RAP, la
// barre ne montre que l'image 0, comme le mode I. Correction non triviale (départ du décodage sur
// une P, images pas encore correctes) : test marqué « échec attendu » ; retirer `test.fail` une fois
// le moteur corrigé.
test("rap mode keeps the recovery points of an intra refresh stream", async ({ app }) => {
  test.fail(true, "défaut ouvert : point de reprise sur une P non retenu comme RAP par le moteur");
  covers("NAV.MODE.01");
  const starts = intraRefreshStarts();
  await app.openFile("h264_360p_intra_refresh.ts");
  const { page } = app;
  await expect(thumbs(page)).toHaveCount(7);
  // RAP : l'image 0 et chaque point de reprise ; hors de l'image 0, des P.
  await page.getByRole("radio", { name: "RAP" }).click();
  await expect(page.getByRole("radio", { name: "RAP" })).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => shownPres(page)).toEqual(starts);
  await expect(thumb(page, 0)).toHaveAttribute("data-picture", "I");
  for (const p of starts.slice(1)) {
    await expect(thumb(page, p)).toHaveAttribute("data-picture", "P");
    await expect(thumb(page, p)).not.toHaveAttribute("data-rap", "none");
  }
});

test("mouse wheel scrolls the thumbnails of ts_ref without changing the current frame", async ({ app }) => {
  covers("NAV.THUMB.04");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(thumbs(page)).toHaveCount(7);
  await expect.poll(() => shownPres(page)).toEqual([0, 1, 2, 3, 4, 5, 6]);
  await expect(cursor(page)).toHaveAttribute("data-pres", "0");
  // Trois crans de souris (100 px chacun dans Chromium) au-dessus de la barre.
  await thumb(page, 3).hover();
  await page.mouse.wheel(0, 300);
  await expect.poll(() => shownPres(page)).toEqual([3, 4, 5, 6, 7, 8, 9]);
  await expect(cursor(page)).toHaveAttribute("data-pres", "0");
  await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
  // Images des vignettes demandées une fois le défilement arrêté.
  await expect(thumb(page, 9).locator("canvas")).toHaveAttribute("data-state", "ready");
  // « Recentrer » : l'image courante revient dans la barre, sans changer d'image.
  await page.getByTestId("thumb-recenter").click();
  await expect.poll(() => shownPres(page)).toEqual([0, 1, 2, 3, 4, 5, 6]);
  await expect(page.getByTestId("thumb-recenter")).toHaveCount(0);
  await expect(cursor(page)).toHaveAttribute("data-pres", "0");
  // Changement d'image courante après un défilement : la barre se recentre sur elle.
  await page.mouse.wheel(0, 500);
  await expect.poll(async () => (await shownPres(page))[0]).toBe(5);
  await goto(page, "50");
  await expect.poll(() => shownPres(page)).toEqual([47, 48, 49, 50, 51, 52, 53]);
  await expect(thumb(page, 50)).toHaveAttribute("aria-selected", "true");
});

test("goto 50 moves thumbnails and position bar to frame 50", async ({ app }) => {
  covers("NAV.GOTO.01", "UI.SYNC.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
  await goto(page, "50");
  // Vignettes, barre de position et vue Vidéo sur l'image 50.
  await expect(thumb(page, 50)).toHaveAttribute("aria-selected", "true");
  await expect(cursor(page)).toHaveAttribute("data-pres", "50");
  await expect(page.getByTestId("video-info")).toContainText("Prés. 50");
  await expect(page.getByTestId("goto-input")).toHaveValue("50");
  // Valeur non numérique, puis hors limites : refusées avec un message, image inchangée.
  await goto(page, "abc");
  await expect(page.getByTestId("nav-notice")).toContainText("n’est pas un index d’image");
  await goto(page, "1000");
  await expect(page.getByTestId("nav-notice")).toHaveText("L’image 1\u202f000 est au-delà de la dernière image du fichier.");
  await expect(cursor(page)).toHaveAttribute("data-pres", "50");
  await expect(page.getByTestId("video-info")).toContainText("Prés. 50");
});

/** Repères rouges de `tr_cc` aux paquets des attendus 1.4 du manifeste (positions relatives). */
const TR_CC_PACKETS = [5403, 16060, 21361, 21362, 21378, 31922];

/** Repère dont la position est celle du paquet `packet` d'un fichier de `size` octets. */
async function markerAt(page: Page, packet: number, size: number): Promise<Locator> {
  const f = (packet * 188) / size;
  const markers = page.getByTestId("posbar-marker");
  // Repères relus pendant la lecture des messages : le repère se désigne par sa fraction.
  let found: string | undefined;
  await expect
    .poll(async () => {
      const fractions = await markers.evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset["fraction"] ?? ""));
      found = fractions.find((x) => Math.abs(Number(x) - f) <= 0.0005);
      return found !== undefined;
    })
    .toBe(true);
  return page.locator(`[data-testid="posbar-marker"][data-fraction="${found}"]`);
}

test("error markers of tr_cc lead to their frames", async ({ app }) => {
  covers("NAV.BAR.01");
  const path = corpusFile("tr_cc.ts");
  const size = statSync(path).size;
  await app.openFile("tr_cc.ts");
  const { page } = app;
  const bar = page.getByTestId("posbar");
  const box = await bar.boundingBox();
  if (box === null) throw new Error("barre sans boîte");
  // Images des six erreurs 1.4, relevées sur l'enregistrement (paquets 21 361, 21 362 et
  // 21 378 : même image, la 200).
  const frames = [50, 150, 200, 200, 200, 300];
  for (const [k, packet] of TR_CC_PACKETS.entries()) {
    const m = await markerAt(page, packet, size);
    await expect(m).toHaveAttribute("data-severity", "error");
    expect(await m.locator("span").evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(await token(page, "--err"));
    // Clic : image du message ; le curseur, placé à l'octet de l'image, rejoint le repère.
    await m.click();
    const pres = String(frames[k]);
    await expect(cursor(page)).toHaveAttribute("data-pres", pres);
    await expect(page.getByTestId("video-info")).toContainText(`Prés. ${pres}`);
    await expect
      .poll(async () => {
        const left = await cursor(page).evaluate((el) => parseFloat((el as HTMLElement).style.left) / 100);
        return Math.abs(left - (packet * 188) / size);
      })
      .toBeLessThan(0.005);
  }
  // Six erreurs en tout parmi les repères (les avertissements y sont aussi, en orange).
  const errors = await page
    .getByTestId("posbar-marker")
    .evaluateAll((els) => els.reduce((sum, e) => sum + Number((e as HTMLElement).dataset["errors"]), 0));
  expect(errors).toBe(6);
  // Ailleurs dans la barre : l'image la plus proche (500 images, milieu ⇒ 250).
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await expect(cursor(page)).toHaveAttribute("data-pres", "250");
});

test("neighbouring errors of tr_cc share one marker that carries their number", async ({ app }) => {
  covers("NAV.BAR.01");
  const size = statSync(corpusFile("tr_cc.ts")).size;
  await app.openFile("tr_cc.ts");
  const { page } = app;
  // Paquets 21 361, 21 362 et 21 378 du manifeste (image 200) : trop proches pour trois repères,
  // un seul les porte (3 erreurs), avec les avertissements du même endroit. Les 3 erreurs sont les
  // `[[file.expect]]` 21361, 21362 et 21378 du manifeste (source indépendante). Les 4 avertissements
  // (7 messages en tout, « +6 au même endroit ») ne se dérivent pas d'une source indépendante :
  // le manifeste n'attend que des erreurs ; ce nombre est relevé au moteur (injection `swap` de 8 s,
  // continuité et resynchronisations audio), sans contre-vérification ffprobe.
  const shared = await markerAt(page, 21_361, size);
  const last = await markerAt(page, 21_378, size);
  expect(await last.getAttribute("data-fraction")).toBe(await shared.getAttribute("data-fraction"));
  await expect(shared).toHaveAttribute("data-severity", "error");
  await expect(shared).toHaveAttribute("data-errors", "3");
  await expect(shared).toHaveAttribute("data-count", "7");
  await expect(shared).toHaveAttribute("aria-label", /\(\+6 au même endroit\)$/);
  await shared.click();
  await expect(cursor(page)).toHaveAttribute("data-pres", "200");
});

test("warning markers of tr_pts are orange and lead to their frame", async ({ app }) => {
  covers("NAV.BAR.01");
  const size = statSync(corpusFile("tr_pts.ts")).size;
  await app.openFile("tr_pts.ts");
  const { page } = app;
  // Occurrence 2.5 du manifeste (PTS trop espacés, avertissement) : paquet 23 222 sur 0x0101, sans
  // erreur au même endroit.
  const m = await markerAt(page, 23_222, size);
  await expect(m).toHaveAttribute("data-severity", "warning");
  await expect(m).toHaveAttribute("data-errors", "0");
  expect(await m.locator("span").evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(
    await token(page, "--warn"),
  );
  await expect(m).toHaveAttribute("aria-label", /\(2\.5\)/);
  // Cliquable : le curseur quitte l'image 0 et rejoint le repère.
  await expect(cursor(page)).toHaveAttribute("data-pres", "0");
  await m.click();
  await expect(cursor(page)).not.toHaveAttribute("data-pres", "0");
  const pres = await cursor(page).getAttribute("data-pres");
  await expect(page.getByTestId("video-info")).toContainText(`Prés. ${pres}`);
  await expect
    .poll(async () => {
      const left = await cursor(page).evaluate((el) => parseFloat((el as HTMLElement).style.left) / 100);
      return Math.abs(left - (23_222 * 188) / size);
    })
    .toBeLessThan(0.005);
});

test("f8 from frame 0 of tr_cc reaches the first 1.4 error", async ({ app }) => {
  covers("NAV.ERR.01");
  const size = statSync(corpusFile("tr_cc.ts")).size;
  await app.openFile("tr_cc.ts");
  const { page } = app;
  // Première erreur 1.4 du manifeste (paquet 5 403) : son repère mène à son image.
  const first = await markerAt(page, TR_CC_PACKETS[0] ?? 0, size);
  await expect(first).toHaveAttribute("aria-label", /\(1\.4\)/);
  await first.click();
  await expect(cursor(page)).not.toHaveAttribute("data-pres", "0");
  const expected = await cursor(page).getAttribute("data-pres");
  // Depuis l'image 0, F8 mène à la même image.
  await page.getByTestId("nav-first").click();
  await expect(cursor(page)).toHaveAttribute("data-pres", "0");
  await page.getByTestId("view").focus();
  await page.keyboard.press("F8");
  await expect(cursor(page)).toHaveAttribute("data-pres", expected ?? "");
  await expect(page.getByTestId("video-info")).toContainText(`Prés. ${expected}`);
});

test("cut file marks frames before the first rap as undecodable", async ({ app }) => {
  covers("NAV.ORACLE.04");
  await app.openFile("hevc_720p_cut.ts");
  const { page } = app;
  await expect(thumb(page, 0)).toHaveAttribute("data-decodable", "false");
  await expect(thumb(page, 0).getByTestId("thumb-undecodable")).toHaveText("non décodable");
  // Début : première image décodable, un RAP ; toutes celles d'avant sont non décodables.
  await page.getByTestId("nav-first").click();
  await expect(cursor(page)).not.toHaveAttribute("data-pres", "0");
  const first = Number(await cursor(page).getAttribute("data-pres"));
  await expect(thumb(page, first)).toHaveAttribute("data-decodable", "true");
  await expect(thumb(page, first)).not.toHaveAttribute("data-rap", "none");
  for (const p of await shownPres(page)) {
    if (p < first) await expect(thumb(page, p)).toHaveAttribute("data-decodable", "false");
  }
});

/** Copie de `name` du corpus dans un dossier temporaire (retiré par `done`). */
function scratchCopy(name: string): { path: string; done(): void } {
  const dir = mkdtempSync(join(tmpdir(), "ma-nav-"));
  const path = join(dir, name);
  copyFileSync(corpusFile(name), path);
  return { path, done: () => rmSync(dir, { recursive: true, force: true }) };
}

test("file truncated during navigation keeps the previous image and offers a retry", async ({ app }) => {
  const copy = scratchCopy("tr_cc.ts");
  try {
    await app.openPath(copy.path);
    const { page } = app;
    await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
    truncateSync(copy.path, Math.floor(statSync(copy.path).size / 2));
    // Saut lointain : la vue garde l'image 0 et dit la troncature, avec Réessayer.
    await page.getByTestId("nav-last").click();
    const message = page.getByTestId("video-message");
    await expect(message).toContainText("Le fichier a été tronqué pendant la lecture.");
    await expect(message.getByRole("button", { name: "Réessayer" })).toBeVisible();
    await expect(page.getByTestId("video-canvas")).toBeVisible();
    await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
  } finally {
    copy.done();
  }
});

test("file modified during navigation keeps the previous image and offers a retry", async ({ app }) => {
  const copy = scratchCopy("tr_cc.ts");
  try {
    await app.openPath(copy.path);
    const { page } = app;
    await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
    // Même taille, date changée : un paquet réécrit à l'identique au milieu du fichier.
    const fd = openSync(copy.path, "r+");
    const at = Math.floor(statSync(copy.path).size / 2);
    const packet = Buffer.alloc(188);
    readSync(fd, packet, 0, 188, at);
    writeSync(fd, packet, 0, 188, at);
    closeSync(fd);
    // Le moteur revalide le fichier toutes les 32 lectures d'AU (`REVALIDATE_EVERY`,
    // crates/ma-ts/src/source.rs) : des sauts lointains jusqu'au constat. Si cette constante
    // grandit au-delà de ce que huit sauts lisent, ce test échoue sans le message.
    const message = page.getByTestId("video-message");
    let shown = 0;
    for (const target of [400, 100, 300, 200, 450, 150, 350, 250]) {
      await goto(page, String(target));
      await expect(page.getByTestId("video-info").filter({ hasText: `Prés. ${target}` }).or(message)).toBeVisible();
      if (await message.isVisible()) break;
      shown = target;
    }
    await expect(message).toContainText("Le fichier a été modifié pendant la lecture.");
    await expect(message.getByRole("button", { name: "Réessayer" })).toBeVisible();
    // Image précédente gardée.
    await expect(page.getByTestId("video-canvas")).toBeVisible();
    await expect(page.getByTestId("video-info")).toContainText(`Prés. ${shown}`);
  } finally {
    copy.done();
  }
});
