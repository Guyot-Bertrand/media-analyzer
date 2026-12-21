// Panneau Données sur le pont (vrai moteur, corpus généré) : séquence de `ts_ref` et champs non
// applicables d'un H.264 et d'un MPEG-2, image courante (valeurs du moteur : `frame_data`,
// `frames_window`), transport de dix images, autres pistes de `ts_tracks` alignées sur l'image.
// Les valeurs de l'image courante sont écrites en dur, établies sans le moteur (revue finale V-I8) :
// `ffprobe -show_packets` du corpus généré (PTS, DTS, taille et position du PES de chaque AU ; rang de
// présentation = ordre des PTS, rang de décodage = ordre des paquets ; paquet = position / 188) et
// structure du GOP tirée du manifeste (`corpus/manifest.toml` : GOP fermé de 50, POC = rang depuis
// l'IDR). Les réponses du moteur (`engine`) ne servent qu'à savoir quand l'affichage est à jour.
import type { Alignment, FrameItem } from "@contract";
import type { Locator, Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test, type EngineReplies } from "./fixtures";
import { manifestFile } from "./manifest";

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
  // Débit moyen (question 14, 2026-12-20) : Σ des tailles des paquets vidéo de ffprobe
  // (`-show_packets`, une AU par paquet : 152 734 octets) sur la durée de ces paquets (2 s), à
  // l'arrondi de l'affichage (610,9 kbit/s, une décimale).
  const bps = ffprobeVideoRate(corpusFile("ts_ref.ts"));
  const shown = /^(\d+(?:,\d)?) kbit\/s$/.exec(await value(page, "data-bitrate"));
  expect(shown).not.toBeNull();
  expect(Math.abs(Number(shown?.[1]?.replace(",", ".")) - bps / 1000)).toBeLessThanOrEqual(0.05);
});

/** Débit moyen de la 1re vidéo d'après ffprobe : Σ tailles × 8 / Σ durées des paquets, en bit/s. */
function ffprobeVideoRate(path: string): number {
  const out = execFileSync(
    "ffprobe",
    ["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=size,duration", "-of", "compact=p=0", path],
    { encoding: "utf8", timeout: 60_000, killSignal: "SIGKILL" },
  );
  // Une ligne par paquet, « clé=valeur » séparés par « | » (ffprobe range les champs à sa façon).
  let bytes = 0;
  let ticks = 0;
  for (const line of out.split("\n")) {
    const f: Record<string, string> = Object.fromEntries(
      line.split("|").map((kv) => kv.split("=") as [string, string]),
    );
    if (f["size"] === undefined) continue;
    bytes += Number(f["size"]);
    ticks += Number(f["duration"]);
  }
  expect(ticks).toBeGreaterThan(0);
  return (bytes * 8) / (ticks / 90_000);
}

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
  // L'en-tête du flux garde l'écriture courte (question 14, 2026-12-20 : les deux gardées).
  await expect(page.getByTestId("stream-head")).toContainText("720 × 576i50");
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

test("picture data changes with the current frame", async ({ app }) => {
  covers("DATA.PIC.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  // Image 0 (question 14, 2026-12-20) : l'IDR porte VPS, SPS, PPS et SEI (FFmpeg `trace_headers`,
  // 1re AU : Video Parameter Set, Sequence Parameter Set, Picture Parameter Set, puis SEI préfixe).
  await expectValue(page, "data-pres", "0");
  await expectValue(page, "data-params", "VPS · SPS · PPS · SEI");
  // Image 25, dans le GOP de 50 images. ffprobe : PES de PTS 174 600 (= 129 600 + 25 × 1 800),
  // 28e en ordre des paquets (rang de décodage 27), 531 octets.
  await goto(page, 25);
  await expectValue(page, "data-pres", "25");
  await expectValue(page, "data-size", "531 octets");
  // GOP fermé de 50, 3 B : B non référence, POC = rang de présentation depuis l'IDR, une tranche,
  // pas de tiles (grille 1 × 1).
  await expectValue(page, "data-decode", "27");
  await expectValue(page, "data-poc", "25");
  await expectValue(page, "data-type", "TRAIL_N (0)");
  await expect(row(page, "data-type").locator(".dp-badge")).toHaveText("B");
  await expectValue(page, "data-structure", "Image (frame)");
  await expectValue(page, "data-scan", "Progressif");
  await expectValue(page, "data-slices", "1 · 1 × 1");

  // Image voisine : les données suivent l'image courante. ffprobe : PTS 176 400, rang de décodage
  // 26, 410 octets ; POC 26 (même GOP).
  await goto(page, 26);
  await expectValue(page, "data-pres", "26");
  await expectValue(page, "data-poc", "26");
  await expectValue(page, "data-decode", "26");
  await expectValue(page, "data-size", "410 octets");
});

test("gop timecode of mpeg2_576i_closed is shown on its i frames only", async ({ app }) => {
  covers("DATA.PIC.01");
  await app.openFile("mpeg2_576i_closed.ts");
  const { page } = app;
  // FFmpeg `trace_headers` : un en-tête de GOP devant chaque I (images 0, 13, 26 en présentation,
  // ffprobe `pict_type`), time_code 4 096, 4 109 et 4 161, soit (drop_frame, heures, minutes,
  // marqueur, secondes, images) 00:00:00:00, 00:00:00:13 et 00:00:01:01.
  const timecode = panel(page).locator('[data-testid="kv"][data-key="data-timecode"]');
  await expectValue(page, "data-timecode", "00:00:00:00");
  await goto(page, 13);
  await expectValue(page, "data-timecode", "00:00:00:13");
  await expect(row(page, "data-type").locator(".dp-badge")).toHaveText("I");
  // Image sans en-tête de GOP (une B du même GOP) : pas de timecode.
  await goto(page, 14);
  await expectValue(page, "data-pres", "14");
  await expect(row(page, "data-type").locator(".dp-badge")).toHaveText("B");
  await expect(timecode).toHaveCount(0);
  await goto(page, 26);
  await expectValue(page, "data-timecode", "00:00:01:01");
});

test("afd inserted in h264_360p_afd is shown and absent elsewhere", async ({ app }) => {
  covers("DATA.PIC.01");
  // AFD du manifeste, inséré dans chaque image par le générateur du corpus et vérifié avec ffprobe.
  const afd = String(manifestFile("h264_360p_afd").keys["afd"]);
  expect(afd).toBe("10");
  await app.openFile("h264_360p_afd.ts");
  const { page } = app;
  await expectValue(page, "data-afd", afd);
  await goto(page, 37);
  await expectValue(page, "data-pres", "37");
  await expectValue(page, "data-afd", afd);
  // `ts_ref` n'en porte pas : pas de ligne AFD.
  await app.openFile("ts_ref.ts");
  await expectValue(page, "data-codec", "HEVC / H.265");
  await expectValue(page, "data-pres", "0");
  await expect(panel(page).locator('[data-testid="kv"][data-key="data-afd"]')).toHaveCount(0);
});

test("transport data of ten ts_ref frames", async ({ app }) => {
  covers("DATA.TS.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await openTab(page, "Transport");
  // ffprobe (`-select_streams v:0 -show_packets`), images 0 à 9 en ordre de présentation :
  // [PTS, DTS, position du premier paquet du PES]. Paquet n° = position / 188.
  const FRAMES: readonly (readonly [number, number, number])[] = [
    [129_600, 126_000, 564],
    [131_400, 131_400, 45_120],
    [133_200, 129_600, 30_080],
    [135_000, 133_200, 60_160],
    [136_800, 127_800, 15_040],
    [138_600, 138_600, 105_092],
    [140_400, 136_800, 90_052],
    [142_200, 140_400, 120_132],
    [144_000, 135_000, 75_388],
    [145_800, 145_800, 165_064],
  ];
  for (const [pres, [pts, dts, offset]] of FRAMES.entries()) {
    if (pres > 0) await goto(page, pres);
    await expectValue(page, "data-pts", `${fr(pts)} · ${sec(pts)}`);
    await expectValue(page, "data-dts", `${fr(dts)} · ${sec(dts)}`);
    // Écart au premier PTS du flux (image 0).
    const delta = pts - 129_600;
    await expectValue(page, "data-pts-delta", `${fr(delta)} · ${sec(delta)}`);
    await expectValue(page, "data-pid", "0x0100 (256)");
    await expectValue(page, "data-packet", fr(offset / 188));
    await expectValue(page, "data-offset", fr(offset));
    await expectValue(page, "data-offset-hex", `0x${offset.toString(16).toUpperCase()}`);
  }
});

test("other tracks aligned on the frame in ts_tracks", async ({ app, engine }) => {
  covers("DATA.ALIGN.01");
  await app.openFile("ts_tracks.ts");
  const { page } = app;
  await openTab(page, "Transport");
  const tracks = panel(page).getByTestId("data-group-tracks");
  // Image 10 : sous-titres DVB au PTS de l'image, trames des trois pistes audio qui chevauchent
  // [169 200, 172 800) (25 i/s). ffprobe (`-show_packets` de chaque piste : PTS et durée de chaque
  // trame) : MP2 (2 160 ticks) 169 018 et 171 178 ; AC-3 (2 880) 167 280 et 170 160 ; AAC LATM
  // (1 920) 167 760, 169 680 et 171 600 ; sous-titres DVB : PES de PTS 169 200.
  const EXPECTED: Record<string, readonly number[]> = {
    "0x0101": [169_018, 171_178],
    "0x0102": [167_280, 170_160],
    "0x0103": [167_760, 169_680, 171_600],
    "0x0104": [169_200],
  };
  await goto(page, 10);
  await expect
    .poll(() =>
      engine
        .of("alignment")
        .map((r) => r.value as Alignment)
        .some((a) => a.pres_idx === 10 && a.tracks.every((t) => t.status.type === "complete")),
    )
    .toBe(true);
  for (const [pid, times] of Object.entries(EXPECTED)) {
    const line = tracks.locator('[data-testid="kv"]').filter({ hasText: pid });
    await expect(line).toHaveCount(1);
    await expect(line).toHaveAttribute("data-key", pid === "0x0104" ? "data-track-subtitles" : "data-track-audio");
    const text = plain(await line.getByTestId("kv-text").textContent());
    for (const pts of times) expect(text).toContain(`PTS ${fr(pts)}`);
    // Aucune autre trame rattachée à l'image.
    expect(text.match(/PTS \d/g)?.length ?? 0).toBe(times.length);
  }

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

// Tâche 17c, A1, revue en M7 (3e partie, Tâche 6) : deux vidéos de `mpts_3prog` (images
// distinctes, mêmes PTS) réunies dans un seul programme avec la piste MPEG audio de `ts_tracks`
// (FFmpeg, copie sans réencodage : 0x0100, 0x0101, 0x0102). Depuis M8-0, le moteur aligne la 2e
// vidéo (0x0101) dans son propre repère, sans image jumelle. Choisie dans l'arbre, l'onglet Transport montre à chaque pas les
// paquets de son image et la piste audio alignée, sans note de refus, jamais « Chargement » ; les
// autres vues (Séquence / Image, Syntaxe, Débits, Vidéo) lisent la vidéo choisie.
function twoVideosOneProgram(): string {
  const dir = mkdtempSync(join(tmpdir(), "ma-two-videos-"));
  const out = join(dir, "two_videos.ts");
  const inputs = ["-i", corpusFile("mpts_3prog.ts"), "-i", corpusFile("ts_tracks.ts")];
  const maps = ["-map", "0:v:0", "-map", "0:v:1", "-map", "1:a:0"];
  execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", ...inputs, ...maps, "-c", "copy", "-f", "mpegts", out], {
    timeout: 60_000,
    killSignal: "SIGKILL",
  });
  return out;
}

/** Images de la piste 0x0101 rendues par `frames_window`. */
function secondaryItems(engine: EngineReplies): FrameItem[] {
  return engine
    .of("frames_window")
    .map((r) => r.value as { video: number; items: FrameItem[] })
    .filter((v) => v.video === 0x101)
    .flatMap((v) => v.items);
}

/** Vrai si `method` a été demandée pour l'image `decodeIdx` de la piste 0x0101. */
function askedFor(engine: EngineReplies, method: string, decodeIdx: number): boolean {
  return engine.of(method).some((r) => {
    const q = r.request as { video: number; decode_idx: number };
    return q.video === 0x101 && q.decode_idx === decodeIdx;
  });
}

test("every view follows a secondary video of a program", async ({ app, engine }) => {
  covers("DATA.TS.01", "DATA.ALIGN.01");
  const file = twoVideosOneProgram();
  try {
    await app.openPath(file);
    const { page } = app;
    await openTab(page, "Transport");
    await expectValue(page, "data-pid", "0x0100 (256)");
    const pick = page.locator('[data-testid="tree-row"][data-node="pid:257"]');
    await pick.click();
    await expect(pick).toHaveAttribute("aria-selected", "true");
    await expectValue(page, "data-pid", "0x0101 (257)");
    // Chaque passage par « Chargement » est noté, entre deux lectures du test comprises.
    await page.evaluate(() => {
      const w = window as unknown as { loadingSeen: number };
      w.loadingSeen = 0;
      const p = document.querySelector('[data-testid="data-panel"] [role="tabpanel"]');
      if (p === null) throw new Error("panneau absent");
      new MutationObserver(() => {
        if (p.textContent?.includes("Chargement") === true) w.loadingSeen += 1;
      }).observe(p, { subtree: true, childList: true, characterData: true });
    });
    const audio = panel(page).getByTestId("data-group-tracks").locator('[data-key="data-track-audio"]');
    await page.getByTestId("view").focus();
    for (let pres = 1; pres <= 10; pres++) {
      await page.keyboard.press("ArrowRight");
      await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", String(pres));
      // Image de la piste choisie, lue par le moteur, puis montrée : son paquet de début de PES.
      const item = (): FrameItem | undefined => secondaryItems(engine).find((i) => i.pres_idx === pres);
      // Alignement rendu pour la vidéo choisie : une réponse, pas un refus.
      const aligned = (): Alignment | undefined =>
        engine
          .of("alignment")
          .map((r) => r.value as Alignment)
          .find((a) => a.video === 0x101 && a.pres_idx === pres);
      await expect.poll(() => item() !== undefined && aligned() !== undefined).toBe(true);
      const packet = item()?.packet ?? null;
      expect(packet).not.toBeNull();
      expect(aligned()?.tracks.find((t) => t.pid === 0x102)?.units.length ?? 0).toBeGreaterThan(0);
      await expect(panel(page).locator('[role="tabpanel"]')).not.toHaveAttribute("aria-busy", "true");
      await expectValue(page, "data-pid", "0x0101 (257)");
      await expectValue(page, "data-packet", fr(packet ?? -1));
      await expect.poll(async () => plain(await audio.getByTestId("kv-text").textContent())).toContain("0x0102");
      await expect(panel(page).getByTestId("data-tracks-refused")).toHaveCount(0);
    }
    expect(await page.evaluate(() => (window as unknown as { loadingSeen: number }).loadingSeen)).toBe(0);
    await expect(panel(page).getByRole("alert")).toHaveCount(0);
    // Les autres vues lisent la vidéo choisie, à l'image courante (10).
    const decodeIdx = secondaryItems(engine).find((i) => i.pres_idx === 10)?.decode_idx ?? -1;
    expect(decodeIdx).toBeGreaterThanOrEqual(0);
    await openTab(page, "Séquence / Image");
    await expect.poll(() => askedFor(engine, "frame_data", decodeIdx)).toBe(true);
    const views = page.getByRole("tablist", { name: "Vues d’analyse" });
    await views.getByRole("tab", { name: "Syntaxe" }).click();
    await expect.poll(() => askedFor(engine, "syntax_frame", decodeIdx)).toBe(true);
    await views.getByRole("tab", { name: "Débits" }).click();
    await expect.poll(() => engine.of("bitrate_series").some((r) => (r.request as { video?: number | null }).video === 0x101)).toBe(true);
  } finally {
    rmSync(dirname(file), { recursive: true, force: true });
  }
});

/** PTS (ticks de 90 kHz) des paquets du flux `selector` de `file`, dans l'ordre du fichier (`ffprobe`). */
function packetPts(file: string, selector: string): number[] {
  const out = execFileSync("ffprobe", ["-v", "error", "-select_streams", selector, "-show_entries", "packet=pts", "-of", "csv=p=0", file], {
    timeout: 60_000,
    killSignal: "SIGKILL",
    encoding: "utf8",
  });
  return out
    .split("\n")
    .map((l) => l.replace(/,/g, "").trim())
    .filter((l) => l !== "")
    .map(Number);
}

// M8-0, Tâche 9 (DATA.ALIGN.01) : `ts_two_videos`, deux vidéos dans un programme (0x0100 à 25 i/s
// et 0x0110 à 50 i/s, décalée de 1,5 s, avec une rupture de PTS à l'image 525 de 0x0110) et la
// piste audio 0x0101. On choisit 0x0110 : l'onglet Transport liste les paquets audio de l'image
// avec leur PTS, sans note de refus. Valeurs attendues relevées avec `ffprobe` (PTS des images de
// 0x0110 avant la rupture, durée 1 800 ticks ; trames MP2 de 2 160 ticks qui chevauchent l'image).
// Après la rupture, l'image est soit alignée (trames du fichier, PTS connus de `ffprobe`), soit
// proche de la discontinuité (aucune unité) ; jamais un refus.
test("audio of ts_two_videos is aligned on the frames of the second video", async ({ app, engine }) => {
  covers("DATA.ALIGN.01");
  const file = corpusFile("ts_two_videos.ts");
  const frames = packetPts(file, "v:1").slice(0, 525).sort((a, b) => a - b);
  const audio = packetPts(file, "a:0");
  const FRAME = 1800;
  const FRAME_AUDIO = 2160;
  await app.openFile("ts_two_videos.ts");
  const { page } = app;
  await openTab(page, "Transport");
  const pick = page.locator('[data-testid="tree-row"][data-node="pid:272"]');
  await pick.click();
  await expect(pick).toHaveAttribute("aria-selected", "true");
  await expectValue(page, "data-pid", "0x0110 (272)");
  const tracks = panel(page).getByTestId("data-group-tracks");
  const alignmentOf = (pres: number): Alignment | undefined =>
    engine
      .of("alignment")
      .map((r) => r.value as Alignment)
      .findLast((a) => a.video === 0x110 && a.pres_idx === pres);
  const shownAudio = async (): Promise<string> => plain(await tracks.locator('[data-key="data-track-audio"]').getByTestId("kv-text").textContent());
  for (const pres of [10, 100, 300]) {
    await goto(page, pres);
    await expect.poll(() => alignmentOf(pres) !== undefined).toBe(true);
    const start = frames[pres] ?? -1;
    const wanted = audio.filter((pts) => pts < start + FRAME && pts + FRAME_AUDIO > start);
    expect(wanted.length).toBeGreaterThan(0);
    await expect.poll(shownAudio).toContain(`PTS ${fr(wanted[0] ?? -1)}`);
    const text = await shownAudio();
    for (const pts of wanted) expect(text).toContain(`PTS ${fr(pts)}`);
    expect(text.match(/PTS \d/g)?.length ?? 0).toBe(wanted.length);
    await expect(tracks.getByTestId("data-tracks-refused")).toHaveCount(0);
  }
  // Après la rupture (image 525 de décodage) : jamais un refus ; les trames rendues, s'il y en a,
  // sont des trames du fichier.
  await goto(page, 800);
  await expect.poll(() => alignmentOf(800) !== undefined).toBe(true);
  await expect(panel(page).locator('[role="tabpanel"]')).not.toHaveAttribute("aria-busy", "true");
  await expect(tracks.getByTestId("data-tracks-refused")).toHaveCount(0);
  const units = alignmentOf(800)?.tracks.find((t) => t.pid === 0x101)?.units ?? [];
  for (const u of units) expect(audio).toContain(u.pts33 ?? -1);
  await expect(panel(page).getByRole("alert")).toHaveCount(0);
});
