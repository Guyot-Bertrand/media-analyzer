// Arbre de structure sur le pont (vrai moteur, corpus généré). Valeurs attendues en dur, tirées des
// critères (`requirements/mvp/structure.yaml`) et du manifeste du corpus, jamais de la réponse du
// moteur : nœuds et PID de `ts_ref` (STRUCT.TREE.01), porteur du PCR sur la vidéo (`ts_ref`) et sur
// un PID dédié (`ts_pcr_pid`, STRUCT.TREE.02), flux VC-1 et AC-4 non analysés de `ts_unsupported`
// (STRUCT.TREE.04), première vidéo choisie à l'ouverture (STRUCT.TREE.06), LED agrégées des
// erreurs de continuité de `tr_cc` (STRUCT.TREE.07).
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";

// Analyse lancée à l'ouverture : les erreurs de continuité de tr_cc viennent de l'analyse transport.
bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n' });

// Fenêtre large : arbre affiché par défaut.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Attente bornée de la fin de l'analyse transport (garde, pas un minutage de test). */
const ANALYSIS_TIMEOUT_MS = 60_000;

const row = (page: Page, node: string): Locator => page.locator(`[data-testid="tree-row"][data-node="${node}"]`);
const label = (page: Page, node: string): Locator => row(page, node).getByTestId("tree-label");

/** Identifiants des lignes de l'arbre, dans l'ordre affiché. */
function nodes(page: Page): Promise<(string | null)[]> {
  return page.getByTestId("tree-row").evaluateAll((els) => els.map((e) => e.getAttribute("data-node")));
}

/** PID hexadécimal et décimal affichés d'une ligne. */
async function pidOf(page: Page, node: string): Promise<[string, string]> {
  return [
    (await row(page, node).getByTestId("tree-pid-hex").textContent()) ?? "",
    (await row(page, node).getByTestId("tree-pid-dec").textContent()) ?? "",
  ];
}

test("ts_ref tree has exactly its nodes and pids", async ({ app }) => {
  covers("STRUCT.TREE.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(page.getByTestId("tree-row")).toHaveCount(9);
  // PAT, SDT, programme 1 (PMT 0x1000) et ses cinq flux ; pas de CAT.
  expect(await nodes(page)).toEqual(["ts", "pat", "sdt", "prog:1", "pid:256", "pid:257", "pid:258", "pid:259", "pid:500"]);
  await expect(row(page, "ts").getByTestId("tree-info")).toHaveText("TSID 1 · paquets de 188\u00a0o");
  await expect(label(page, "prog:1")).toHaveText(/^Programme 1/);
  expect(await pidOf(page, "pat")).toEqual(["0x0000", "0"]);
  expect(await pidOf(page, "sdt")).toEqual(["0x0011", "17"]);
  expect(await pidOf(page, "prog:1")).toEqual(["0x1000", "4096"]);
  expect(await pidOf(page, "pid:256")).toEqual(["0x0100", "256"]);
  expect(await pidOf(page, "pid:257")).toEqual(["0x0101", "257"]);
  expect(await pidOf(page, "pid:258")).toEqual(["0x0102", "258"]);
  expect(await pidOf(page, "pid:259")).toEqual(["0x0103", "259"]);
  expect(await pidOf(page, "pid:500")).toEqual(["0x01F4", "500"]);
  // Type de chaque flux ; la vidéo dit sa définition et sa fréquence d'images (1280 × 720, 50 i/s).
  await expect(label(page, "pid:256")).toHaveText("Vidéo HEVC");
  await expect(label(page, "pid:257")).toHaveText("Audio AAC (ADTS)");
  await expect(label(page, "pid:258")).toHaveText("Audio E-AC-3");
  await expect(label(page, "pid:259")).toHaveText("Sous-titres");
  await expect(label(page, "pid:500")).toHaveText("SCTE-35");
  await expect(row(page, "pid:259").getByTestId("tree-info")).toHaveText("non analysé · stream_type 0x06");
  await expect(row(page, "pid:500").getByTestId("tree-info")).toHaveText("non analysé · stream_type 0x86");
  await expect(row(page, "pid:256").getByTestId("tree-video-info")).toHaveText(/^1280\u00a0×\u00a0720 · 50\u00a0im\/s · /);
});

/** Couleurs calculées des jetons `--text-3` (grisé) et `--text` (ligne analysée). */
function textColours(page: Page): Promise<{ grey: string; text: string }> {
  return page.evaluate(() => {
    const probe = document.createElement("span");
    document.body.append(probe);
    probe.style.color = "var(--text-3)";
    const grey = getComputedStyle(probe).color;
    probe.style.color = "var(--text)";
    const text = getComputedStyle(probe).color;
    probe.remove();
    return { grey, text };
  });
}

test("ts_tr tree has its cat node", async ({ app }) => {
  covers("STRUCT.TREE.01");
  // Question 14 (2026-12-20). TSDuck (`tstables`, source indépendante du moteur) : PAT de TS ID 1
  // (programme 1 en PMT 0x1000, programme 2 en PMT 0x1001), CAT sur le PID 0x0001, PMT 1 : AVC
  // 0x0100 et MPEG-1 Audio 0x0101 ; PMT 2 : MPEG-1 Audio 0x0201.
  await app.openFile("ts_tr.ts");
  const { page } = app;
  await expect(page.getByTestId("tree-row")).toHaveCount(9);
  expect(await nodes(page)).toEqual(["ts", "pat", "cat", "sdt", "prog:1", "pid:256", "pid:257", "prog:2", "pid:513"]);
  await expect(label(page, "cat")).toHaveText(/^CAT/);
  expect(await pidOf(page, "cat")).toEqual(["0x0001", "1"]);
  expect(await pidOf(page, "prog:1")).toEqual(["0x1000", "4096"]);
  expect(await pidOf(page, "prog:2")).toEqual(["0x1001", "4097"]);
  await expect(row(page, "ts").getByTestId("tree-info")).toContainText("TSID 1");
});

test("unanalysed subtitles and scte-35 of ts_ref are greyed", async ({ app }) => {
  covers("STRUCT.TREE.04");
  // Question 14 (2026-12-20) : sous-titres 0x0103 et SCTE-35 0x01F4 de `ts_ref`, non analysés
  // (mention de leur ligne d'information, STRUCT.TREE.01), en style grisé ; la vidéo et les deux
  // audios ne le sont pas.
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(page.getByTestId("tree-row")).toHaveCount(9);
  const colours = await textColours(page);
  for (const node of ["pid:259", "pid:500"]) {
    await expect(row(page, node)).toHaveAttribute("data-analysed", "false");
    await expect(row(page, node).getByTestId("tree-info")).toContainText("non analysé");
    await expect(label(page, node)).toHaveCSS("font-style", "italic");
    await expect(row(page, node)).toHaveCSS("color", colours.grey);
  }
  for (const node of ["pid:256", "pid:257", "pid:258"]) {
    await expect(row(page, node)).toHaveAttribute("data-analysed", "true");
    await expect(label(page, node)).toHaveCSS("font-style", "normal");
  }
});

test("pcr carrier is badged on video and on a dedicated pid", async ({ app }) => {
  covers("STRUCT.TREE.02");
  const { page } = app;
  // ts_ref : PCR porté par la vidéo 0x0100.
  await app.openFile("ts_ref.ts");
  await expect(page.getByTestId("tree-row")).toHaveCount(9);
  await expect(row(page, "pid:256").getByTestId("tree-pcr")).toHaveText("PCR");
  await expect(page.getByTestId("tree-pcr")).toHaveCount(1);
  // ts_pcr_pid : PCR_PID = 0x01FF, sans flux élémentaire ; la vidéo ne le porte plus.
  await app.openFile("ts_pcr_pid.ts");
  const pcr = row(page, "prog:1/pcr");
  await expect(pcr).toBeVisible();
  expect(await pidOf(page, "prog:1/pcr")).toEqual(["0x01FF", "511"]);
  await expect(pcr.getByTestId("tree-pcr")).toHaveText("PCR");
  await expect(page.getByTestId("tree-pcr")).toHaveCount(1);
  await expect(row(page, "prog:1").getByTestId("tree-info")).toContainText("PCR_PID 0x01FF");
  // Rangée sous le programme 1, après ses flux.
  expect((await nodes(page)).slice(3)).toEqual(["prog:1", "pid:256", "pid:257", "pid:258", "pid:259", "pid:500", "prog:1/pcr"]);
});

test("unsupported streams are greyed as not analysed", async ({ app }) => {
  covers("STRUCT.TREE.04");
  await app.openFile("ts_unsupported.ts");
  const { page } = app;
  const vc1 = row(page, "pid:260");
  const ac4 = row(page, "pid:261");
  // Libellé générique et mention « non analysé » sur la ligne d'information (le moteur le dit).
  await expect(label(page, "pid:260")).toHaveText("Vidéo");
  await expect(label(page, "pid:261")).toHaveText("Audio");
  await expect(row(page, "pid:260").getByTestId("tree-info")).toHaveText("non analysé · stream_type 0xEA");
  await expect(row(page, "pid:261").getByTestId("tree-info")).toHaveText("AC-4 · non analysé · stream_type 0x06");
  expect(await pidOf(page, "pid:260")).toEqual(["0x0104", "260"]);
  expect(await pidOf(page, "pid:261")).toEqual(["0x0105", "261"]);
  // Style grisé : italique, couleur `--text-3` (celle d'une ligne analysée est `--text`).
  const colours = await textColours(page);
  for (const r of [vc1, ac4]) {
    await expect(r).toHaveAttribute("data-analysed", "false");
    await expect(r.getByTestId("tree-label")).toHaveCSS("font-style", "italic");
    await expect(r).toHaveCSS("color", colours.grey);
  }
  // La vidéo HEVC et l'AAC du même programme sont analysés, ni grisés ni en italique.
  for (const node of ["pid:256", "pid:257"]) {
    await expect(row(page, node)).toHaveAttribute("data-analysed", "true");
    await expect(label(page, node)).toHaveCSS("font-style", "normal");
  }
});

test("first video is selected and frame 0 shown on open", async ({ app }) => {
  covers("STRUCT.TREE.06");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  // Flux 0x0100 sélectionné sans action de l'utilisateur, image 0 courante et dessinée.
  await expect(row(page, "pid:256")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator('[data-testid="tree-row"][aria-selected="true"]')).toHaveCount(1);
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", "0");
  await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
  await expect(page.locator('[data-testid="thumb"][data-pres="0"]')).toBeVisible();
});

test("continuity errors light the stream programme and ts leds", async ({ app }) => {
  covers("STRUCT.TREE.07");
  await app.openFile("tr_cc.ts");
  const { page } = app;
  // Cinq erreurs 1.4 sur 0x0101 (manifeste) : audio, programme 1 et Transport Stream en erreur.
  await expect(row(page, "pid:257")).toHaveAttribute("data-led", "err", { timeout: ANALYSIS_TIMEOUT_MS });
  await expect(row(page, "pid:257")).toHaveAttribute("data-tip", /^5 erreurs( · |$)/, { timeout: ANALYSIS_TIMEOUT_MS });
  await expect(row(page, "prog:1")).toHaveAttribute("data-led", "err");
  await expect(row(page, "ts")).toHaveAttribute("data-led", "err");
  // 0x0201, programme 2, sans message : LED OK.
  await expect(row(page, "pid:513")).toHaveAttribute("data-led", "ok");
  expect(await pidOf(page, "pid:513")).toEqual(["0x0201", "513"]);
  // Résumé des messages en tête de l'infobulle (suivi de la mention du PCR, porté par 0x0201).
  await expect(row(page, "pid:513")).toHaveAttribute(
    "data-tip",
    "Aucun message — Ce flux porte le PCR du programme (PCR_PID dans la PMT)",
  );
});

test("warnings alone light the stream programme and ts leds orange", async ({ app }) => {
  covers("STRUCT.TREE.07");
  // Question 14 (2026-12-20) : `tr_pts` n'a qu'un avertissement (2.5 sur 0x0101, attendu du
  // manifeste) et aucune erreur : le flux 0x0101, le programme 1 et le Transport Stream passent à
  // l'avertissement (orange) ; la vidéo 0x0100 et le programme 2 restent OK.
  await app.openFile("tr_pts.ts");
  const { page } = app;
  await expect(row(page, "pid:257")).toHaveAttribute("data-led", "warn", { timeout: ANALYSIS_TIMEOUT_MS });
  await expect(row(page, "prog:1")).toHaveAttribute("data-led", "warn");
  await expect(row(page, "ts")).toHaveAttribute("data-led", "warn");
  await expect(row(page, "pid:256")).toHaveAttribute("data-led", "ok");
  await expect(row(page, "prog:2")).toHaveAttribute("data-led", "ok");
  // Couleur orange (`--warn`) de la LED du Transport Stream (remplissage de sa forme).
  const warn = await page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.color = "var(--warn)";
    document.body.append(probe);
    const c = getComputedStyle(probe).color;
    probe.remove();
    return c;
  });
  const led = row(page, "ts").locator('.led[data-state="warn"]');
  await expect(led).toHaveCount(1);
  expect(
    await led
      .locator("svg > [fill]")
      .first()
      .evaluate((el) => getComputedStyle(el).fill),
  ).toBe(warn);
});

test("collapsed tree rail selects a stream on the real engine", async ({ app }) => {
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(row(page, "pid:256")).toHaveAttribute("aria-selected", "true");
  await page.getByTestId("tree-hide").click();
  const rail = page.getByTestId("rail-structure");
  const icons = rail.getByTestId("rail-stream");
  await expect(icons).toHaveCount(5);
  await rail.locator('[data-pid="257"]').click();
  await expect(rail.locator('[data-pid="257"]')).toHaveAttribute("aria-pressed", "true");
  // Flux audio sélectionné : onglets du transport, PID affiché en tête de la vue.
  await expect(page.locator(".center-stream")).toContainText("0x0101");
  await rail.getByRole("button", { name: "Afficher le panneau Structure" }).click();
  await expect(row(page, "pid:257")).toHaveAttribute("aria-selected", "true");
});

test("tts file says timing analyses are not guaranteed in the tree", async ({ app }) => {
  covers("STRUCT.OPEN.02");
  await app.openFile("tts_h264.ts");
  const { page } = app;
  await expect(row(page, "ts").getByTestId("tree-info")).toContainText("paquets de 192");
  await expect(page.getByTestId("tts-notice").first()).toHaveText("TTS\u00a0: analyses de temps (PCR, tampons) non garanties");
  await expect(page.getByTestId("tree").locator("xpath=..").getByTestId("tts-notice")).toHaveCount(1);
});

test("ts_ref tree has no timing notice", async ({ app }) => {
  covers("STRUCT.OPEN.02");
  await app.openFile("ts_ref.ts");
  await expect(row(app.page, "ts")).toBeVisible();
  await expect(app.page.getByTestId("tts-notice")).toHaveCount(0);
});

test("of two videos, only the selected one can be green: its sheet alone says that it was judged", async ({ app }) => {
  covers("UI.CONF.STATUS.01");
  await app.openFile("ts_two_videos.ts");
  const { page } = app;
  const videos = page.locator('[data-testid="tree-row"]', { hasText: "Vidéo" });
  await expect(videos).toHaveCount(2);
  await expect(page.getByTestId("status-conformance")).toContainText("erreur", { timeout: ANALYSIS_TIMEOUT_MS });
  // Première vidéo saine ; la seconde a un avertissement, dit quelle que soit la vidéo choisie.
  const [clean, warned] = [videos.nth(0), videos.nth(1)];
  await expect(clean).toHaveAttribute("aria-selected", "true");
  await expect(clean).toHaveAttribute("data-led", "ok");
  await expect(warned).toHaveAttribute("data-led", "warn");
  await warned.click();
  await expect(warned).toHaveAttribute("aria-selected", "true");
  await expect(clean).toHaveAttribute("data-led", "off");
  await expect(clean).toHaveAttribute("data-tip", /contrôle fini, résultat donné quand la vidéo est sélectionnée/);
  await expect(warned).toHaveAttribute("data-led", "warn");
  const dir = process.env["MA_SHOTS_DIR"];
  if (dir !== undefined) await page.screenshot({ path: `${dir}/deux-videos-1920.png` });
  await clean.click();
  await expect(clean).toHaveAttribute("data-led", "ok");
});
