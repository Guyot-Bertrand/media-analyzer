// Panneau Données sur le pont (vrai moteur, corpus généré) : séquence de `ts_ref` et champs non
// applicables d'un H.264 et d'un MPEG-2, image courante (valeurs du moteur : `frame_data`,
// `frames_window`), transport de dix images, autres pistes de `ts_tracks` alignées sur l'image.
// Les valeurs de référence sont les réponses du moteur reçues par la page (`engine`) : le niveau
// `unit` les compare déjà à ffprobe ; ici, l'affichage est comparé au moteur.
import type { Alignment, FrameData, FrameItem, FramesWindow } from "@contract";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test, type EngineReplies } from "./fixtures";

bridgePerFile();

// Fenêtre large : panneau Données affiché par défaut.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
/** Entier au format français de l'interface, espaces simples. */
const fr = (v: number): string => plain(new Intl.NumberFormat("fr").format(v));
/** Ticks de 90 kHz en secondes, trois décimales, virgule française. */
const sec = (v: number): string => `${(v / 90_000).toFixed(3).replace(".", ",")} s`;

const panel = (page: Page): Locator => page.getByTestId("data-panel");
/** Ligne du panneau de clé `keyId` (la première, s'il y en a plusieurs). */
const row = (page: Page, keyId: string): Locator => panel(page).locator(`[data-testid="kv"][data-key="${keyId}"]`).first();
/** Valeur affichée d'une ligne, espaces simples. */
async function value(page: Page, keyId: string): Promise<string> {
  return plain(await row(page, keyId).getByTestId("kv-text").textContent());
}
/** Attend la valeur `expected` sur la ligne `keyId`. */
async function expectValue(page: Page, keyId: string, expected: string): Promise<void> {
  await expect.poll(() => value(page, keyId)).toBe(expected);
}

async function goto(page: Page, pres: number): Promise<void> {
  // Image courante posée d'abord (le champ reprend sa valeur quand elle change).
  await expect(page.getByTestId("posbar-cursor")).toBeAttached();
  const input = page.getByTestId("goto-input");
  await input.fill(String(pres));
  await input.press("Enter");
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", String(pres));
}

/** Dernière image `pres` lue par `frames_window` (vue en mode « toutes »). */
async function itemOf(engine: EngineReplies, pres: number): Promise<FrameItem> {
  let found: FrameItem | undefined;
  await expect
    .poll(() => {
      for (const r of engine.of("frames_window")) {
        const item = (r.value as FramesWindow).items.find((i) => i.pres_idx === pres);
        if (item !== undefined && (r.value as FramesWindow).mode === "all") found = item;
      }
      return found !== undefined;
    })
    .toBe(true);
  if (found === undefined) throw new Error(`image ${pres} jamais lue`);
  return found;
}

/** Dernière réponse `frame_data` de l'image `decode`. */
async function frameDataOf(engine: EngineReplies, decode: number): Promise<FrameData> {
  let found: FrameData | undefined;
  await expect
    .poll(() => {
      found = engine.of("frame_data").map((r) => r.value as FrameData).findLast((f) => f.entry.decode_idx === decode);
      return found !== undefined;
    })
    .toBe(true);
  if (found === undefined) throw new Error(`frame_data ${decode} absent`);
  return found;
}

async function openTab(page: Page, name: string): Promise<void> {
  await panel(page).getByRole("tab", { name }).click();
  await expect(panel(page).getByRole("tab", { name })).toHaveAttribute("aria-selected", "true");
}

test("sequence data of ts_ref", async ({ app }) => {
  covers("DATA.SEQ.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expectValue(page, "data-codec", "HEVC / H.265");
  await expectValue(page, "data-profile", "Main 10");
  await expectValue(page, "data-level", "4.0 · Main tier");
  await expectValue(page, "data-resolution", "1280 × 720");
  await expectValue(page, "data-fps", "50 i/s · progressif");
  await expectValue(page, "data-aspect", "SAR 1:1 / DAR 16:9");
  await expectValue(page, "data-chroma", "4:2:0");
  await expectValue(page, "data-depth", "10 bits luma / chroma");
  await expectValue(page, "data-ctb", "32 × 32");
  // Index complet : 100 images, 2 s (ffprobe, niveau `unit`).
  await expectValue(page, "data-frames", "100");
  await expectValue(page, "data-duration", "00:00:02.000");
  await expect.poll(() => value(page, "data-bitrate")).toMatch(/^\d+(,\d)? (k|M)bit\/s$/);
});

test("sequence data of h264 and mpeg2 mark fields that do not apply", async ({ app }) => {
  covers("DATA.SEQ.01");
  const { page } = app;
  await app.openFile("h264_720p_closed.ts");
  await expectValue(page, "data-codec", "AVC / H.264");
  await expectValue(page, "data-profile", "High");
  await expectValue(page, "data-level", "3.1 · —");
  await expectValue(page, "data-resolution", "1280 × 720");
  await expectValue(page, "data-fps", "25 i/s · progressif");
  await expectValue(page, "data-chroma", "4:2:0");
  await expectValue(page, "data-depth", "8 bits luma / chroma");
  await expectValue(page, "data-ctb", "—");
  await expectValue(page, "data-frames", "250");
  await expectValue(page, "data-duration", "00:00:10.000");

  await app.openFile("mpeg2_576i_closed.ts");
  await expectValue(page, "data-codec", "MPEG-2 Video");
  await expectValue(page, "data-profile", "Main");
  await expectValue(page, "data-level", "Main · —");
  await expectValue(page, "data-resolution", "720 × 576");
  await expectValue(page, "data-fps", "25 i/s · entrelacé");
  await expectValue(page, "data-ctb", "—");
  await expectValue(page, "data-frames", "125");
  await expectValue(page, "data-aspect", "SAR 1:1 / DAR 5:4");
  await expectValue(page, "data-chroma", "4:2:0");
  await expectValue(page, "data-depth", "8 bits luma / chroma");
  await expectValue(page, "data-duration", "00:00:05.000");
  // MPEG-2 : référence temporelle à la place du POC.
  await expect(row(page, "data-tref")).toBeVisible();
  await expect(panel(page).locator('[data-key="data-poc"]')).toHaveCount(0);
});

test("picture data changes with the current frame", async ({ app, engine }) => {
  covers("DATA.PIC.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  // Image 25, dans le GOP de 50 images.
  await goto(page, 25);
  const item = await itemOf(engine, 25);
  const data = await frameDataOf(engine, item.decode_idx);
  expect(data.entry.pres_idx).toBe(25);
  // Taille affichée = taille de l'AU (index) = celle du parseur.
  expect(data.size).toBe(item.size);
  await expectValue(page, "data-size", `${fr(item.size)} octets`);
  // Valeurs relevées sur le moteur (GOP fermé de 50, 3 B) : B non référence, décodée en 27e
  // position, POC = rang de présentation depuis l'IDR, une tranche, pas de tiles (grille 1 × 1).
  expect(item.decode_idx).toBe(27);
  await expectValue(page, "data-decode", "27");
  await expectValue(page, "data-pres", "25");
  await expectValue(page, "data-poc", "25");
  await expectValue(page, "data-type", "TRAIL_N (0)");
  await expect(row(page, "data-type").locator(".dp-badge")).toHaveText("B");
  await expectValue(page, "data-structure", "Image (frame)");
  await expectValue(page, "data-scan", "Progressif");
  await expectValue(page, "data-slices", "1 · 1 × 1");
  // Champs égaux à ceux du parseur (frame_data).
  expect([data.poc, data.pic.nal_unit_name, data.pic.nal_unit_type, data.pic.slices]).toEqual([25, "TRAIL_N", 0, 1]);

  // Image voisine : les données suivent l'image courante.
  await goto(page, 26);
  const next = await itemOf(engine, 26);
  const nextData = await frameDataOf(engine, next.decode_idx);
  await expectValue(page, "data-pres", "26");
  await expectValue(page, "data-poc", String(nextData.poc));
  await expectValue(page, "data-decode", fr(next.decode_idx));
  await expectValue(page, "data-size", `${fr(next.size)} octets`);
  expect(nextData.poc).not.toBe(data.poc);
});

test("transport data of ten ts_ref frames", async ({ app, engine }) => {
  covers("DATA.TS.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await openTab(page, "Transport");
  const first = await itemOf(engine, 0);
  // Image 0 : paquet n° 3 à l'octet 564, PTS du flux 129 600 (relevés de la Tâche 12).
  expect([first.packet, first.offset, first.pts]).toEqual([3, 564, 129_600]);
  for (let pres = 0; pres < 10; pres++) {
    if (pres > 0) await goto(page, pres);
    const item = await itemOf(engine, pres);
    if (item.pts === null || item.dts === null || item.packet === null) throw new Error(`image ${pres} sans horodatage`);
    await expectValue(page, "data-pts", `${fr(item.pts)} · ${sec(item.pts)}`);
    await expectValue(page, "data-dts", `${fr(item.dts)} · ${sec(item.dts)}`);
    const delta = item.pts - 129_600;
    await expectValue(page, "data-pts-delta", `${fr(delta)} · ${sec(delta)}`);
    await expectValue(page, "data-pid", "0x0100 (256)");
    await expectValue(page, "data-packet", fr(item.packet));
    await expectValue(page, "data-offset", fr(item.offset));
    await expectValue(page, "data-offset-hex", `0x${item.offset.toString(16).toUpperCase()}`);
  }
});

test("other tracks aligned on the frame in ts_tracks", async ({ app, engine }) => {
  covers("DATA.ALIGN.01");
  await app.openFile("ts_tracks.ts");
  const { page } = app;
  await openTab(page, "Transport");
  const tracks = panel(page).getByTestId("data-group-tracks");
  // Image 10 : sous-titres DVB au PTS de l'image, trames des trois pistes audio.
  await goto(page, 10);
  let align: Alignment | undefined;
  await expect
    .poll(() => {
      align = engine.of("alignment").map((r) => r.value as Alignment).findLast((a) => a.pres_idx === 10);
      return align?.tracks.every((t) => t.status.type === "complete") ?? false;
    })
    .toBe(true);
  if (align === undefined) throw new Error("alignment absent");
  const audio = align.tracks.filter((t) => t.kind.type === "audio");
  expect(audio.map((t) => t.pid)).toEqual([0x101, 0x102, 0x103]);
  for (const t of align.tracks) {
    const pid = `0x${t.pid.toString(16).toUpperCase().padStart(4, "0")}`;
    const line = tracks.locator('[data-testid="kv"]').filter({ hasText: pid });
    await expect(line).toHaveCount(1);
    await expect(line).toHaveAttribute("data-key", `data-track-${t.kind.type}`);
    const text = plain(await line.getByTestId("kv-text").textContent());
    for (const u of t.units) {
      if (u.pts33 !== null && u.time_kind === "pts") expect(text).toContain(`PTS ${fr(u.pts33)}`);
    }
    if (t.kind.type === "audio") expect(t.units.length).toBeGreaterThan(0);
  }
  const subtitles = align.tracks.find((t) => t.kind.type === "subtitles");
  const video = await itemOf(engine, 10);
  expect(subtitles?.units.map((u) => u.pts33)).toEqual([video.pts]);

  // Section SCTE-35 : rendue pour l'image pendant laquelle elle arrive, marquée « arrivée ».
  let scte: number | null = null;
  for (let pres = 0; pres < 50 && scte === null; pres++) {
    await goto(page, pres);
    await expect
      .poll(() => engine.of("alignment").some((r) => (r.value as Alignment).pres_idx === pres))
      .toBe(true);
    const a = engine.of("alignment").map((r) => r.value as Alignment).findLast((x) => x.pres_idx === pres);
    if (a?.tracks.some((t) => t.kind.type === "scte35" && t.units.length > 0) === true) scte = pres;
  }
  expect(scte).not.toBeNull();
  const section = engine.of("alignment").map((r) => r.value as Alignment).findLast((x) => x.pres_idx === scte)
    ?.tracks.find((t) => t.kind.type === "scte35")?.units[0];
  expect(section?.time_kind).toBe("arrival");
  await expect
    .poll(async () => plain(await tracks.locator('[data-key="data-track-scte35"]').getByTestId("kv-text").textContent()))
    .toContain(`arrivée ${fr(section?.pts33 ?? -1)}`);
});
