// Navigation et synchronisation des vues dans la fenêtre, analyses lancées dès la fin de
// l'indexation (réglages de `wdio.conf.ts`) : `tr_cc` passé à la commande, puis `tr_pcr` et
// `mpts_3prog` déposés (`test_drop`, une fois le premier fichier ouvert : l'interface est alors
// abonnée aux dépôts, sans lire le journal de test). Valeurs attendues lues dans le manifeste du
// corpus (`tests/bridge/manifest.ts`) : occurrences 1.4 de `tr_cc` et 2.4 de `tr_pcr`, nombre
// d'images, `code_modulo`. L'image d'un paquet n'est pas au manifeste : c'est celle que le moteur
// donne au message de ce paquet dans le rapport (colonne Position = paquet × 188), vérifiée côté
// moteur par `first_cc_error_of_tr_cc_leads_to_its_frame` (`ma-tr101290/tests/corpus_oracle.rs`).
// Chaque arrivée sur une image est vérifiée dans toutes les vues, pixels de la vue Vidéo compris
// (`everyViewAt`, lecture commune au pont, `tests/bridge/views.ts`).
import { join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { expected, manifestFile } from "../bridge/manifest";
import { type ViewsExpect, everyViewAt as everyViewAtWith } from "../bridge/views";
import { catalogue, goTo, guardConsole, invoke, session, until, waitFrame, waitOpened } from "./harness";
import { driver } from "./sweep";

/** Fenêtre large : panneaux ouverts, rapport visible (disposition de référence). */
const WIDTH = 1920;
const HEIGHT = 1080;
/** Attente bornée des analyses (garde, pas un minutage de test). */
const ANALYSIS_TIMEOUT_MS = 120_000;
/** PID filtré dans la vue Transport (critère de TS.TR.VIEW.01). */
const FILTER_PID = 0x0100;

/** Texte, espaces (insécables comprises) retirées : nombres formatés relus en chiffres. */
const digits = (s: string | null): string => (s ?? "").replace(/[\s\u00a0\u202f]/g, "");

const everyViewAt = (pres: number, want: ViewsExpect = {}): Promise<void> => everyViewAtWith(driver, pres, want);

/** Ligne `index` du rapport, qui doit exister (sinon échec tout de suite), double-cliquée. */
async function doubleClickRow(index: number): Promise<void> {
  const row = $$('[data-testid="report-row"]')[index];
  if (row === undefined || !(await row.isExisting())) throw new Error(`ligne ${index} du rapport absente`);
  await row.doubleClick();
}

/** Ligne rendue du rapport : message, image, cellules. */
interface Row {
  msg: string;
  pres: number | null;
  current: boolean;
  cells: string[];
}

function reportRows(): Promise<Row[]> {
  return browser.execute(() =>
    [...document.querySelectorAll<HTMLElement>('[data-testid="report-row"]')].map((r) => ({
      msg: r.dataset["msg"] ?? "",
      pres: r.dataset["pres"] === undefined ? null : Number(r.dataset["pres"]),
      current: r.dataset["current"] === "true",
      cells: [...r.querySelectorAll('[role="gridcell"]')].map((c) => c.textContent ?? ""),
    })),
  );
}

/** Ouvre `name` du corpus (dépôt sur l'écran principal) et attend la fin de ses analyses. */
async function dropOpen(name: string): Promise<void> {
  const path = join(session().corpus, name);
  await invoke("test_drop", { paths: [path] });
  await waitOpened(path);
  await waitAnalysed();
}

/** Analyses finies, dites par le rapport. */
async function waitAnalysed(): Promise<void> {
  await until(
    "analyses finies",
    async () => (await $('[data-testid="report-view"]').getAttribute("data-running")) === "false",
    ANALYSIS_TIMEOUT_MS,
  );
}

/** Rapport à plat (sans groupes), filtres de gravité et de famille remis à « tout ». */
async function flatReport(family = ""): Promise<void> {
  const group = $('[data-testid="report-group"]');
  if (await group.isSelected()) await group.click();
  await $('[data-testid="report-family"]').selectByAttribute("value", family);
}

/** Bouton de gravité du rapport dans l'état `pressed`. */
async function chip(severity: "error" | "warning" | "info", pressed: boolean): Promise<void> {
  const el = $(`[data-testid="report-chip-${severity}"]`);
  if ((await el.getAttribute("aria-pressed")) !== String(pressed)) await el.click();
  await until(`filtre ${severity} ${pressed ? "actif" : "inactif"}`, async () => (await el.getAttribute("aria-pressed")) === String(pressed));
}

/**
 * Ligne du rapport de la première erreur 1.4 de `tr_cc` au manifeste (rapport à plat, erreurs
 * seules), désignée par sa position (paquet × 188) ; rend son image.
 */
async function firstCcErrorRow(): Promise<{ index: number; pres: number }> {
  const first = expected("tr_cc", "1.4")[0];
  if (first === undefined) throw new Error("aucune occurrence 1.4 de tr_cc au manifeste");
  const offset = String(first.packet * 188);
  await flatReport();
  await chip("error", true);
  let found: { index: number; pres: number } | null = null;
  await until(`message du paquet ${first.packet} au rapport`, async () => {
    const rows = await reportRows();
    // Ligne du paquet (position) et message 1.4 (« (1.4) » dans le texte du message).
    const index = rows.findIndex((r) => r.cells.some((c) => digits(c) === offset) && r.cells.some((c) => c.includes("(1.4)")));
    const pres = rows[index]?.pres;
    found = index < 0 || pres === undefined || pres === null ? null : { index, pres };
    return found !== null;
  });
  if (found === null) throw new Error("inaccessible");
  return found;
}

/** Ligne `tr-row` de l'indicateur `code` dans la vue Transport. */
const trRow = (code: string) => $(`[data-testid="tr-row"][data-code="${code}"]`);

/** Paquet de la première occurrence d'une ligne de la vue Transport (infobulle « Paquet n »). */
async function firstPacket(code: string): Promise<number | null> {
  const tip = await trRow(code).$('[data-testid="tr-first"]').getAttribute("data-tip");
  const m = /Paquet[\s\u00a0\u202f]+(\d[\d\s\u00a0\u202f]*)/.exec(tip ?? "");
  return m === null ? null : Number(digits(m[1] ?? ""));
}

describe("sync", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("sync.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await browser.setWindowSize(WIDTH, HEIGHT);
    // Sous Xvfb (sans gestionnaire de fenêtres) : taille extérieure = intérieure.
    await until(`fenêtre de ${WIDTH} px`, async () => (await browser.execute(() => window.innerWidth)) === WIDTH);
    await waitAnalysed();
    await waitFrame(0);
  });

  it("next error from frame 0 of tr_cc reaches the first 1.4 error of the manifest", async () => {
    covers("NAV.ERR.01");
    const { pres } = await firstCcErrorRow();
    expect(pres).toBeGreaterThan(0);
    await goTo(0);
    await everyViewAt(0);
    // Bouton « Erreur suivante » de la barre d'outils.
    await $(`.titlebar [role="toolbar"] button[aria-label="${catalogue("fr", "tb-next-error")}"]`).click();
    // Filtre « erreurs » actif : la ligne de l'erreur est rendue et marquée courante.
    await everyViewAt(pres, { someMessage: true });
    await chip("error", false);
  });

  it("double click on the first 1.4 error of tr_cc moves every view to its frame", async () => {
    covers("RPT.NAV.01");
    await goTo(0);
    const { index, pres } = await firstCcErrorRow();
    await everyViewAt(0);
    await doubleClickRow(index);
    await everyViewAt(pres, { someMessage: true });
    await chip("error", false);
  });

  it("thumbnails report bitrate graph and goto move every view to the same frame on tr_cc", async () => {
    covers("UI.SYNC.01");
    const frames = manifestFile("tr_cc").frames;
    await flatReport("transport");
    await goTo(0);
    await everyViewAt(0);
    // Vignettes : clic sur l'image 3.
    await $('[data-testid="thumb"][data-pres="3"]').click();
    await everyViewAt(3);
    // Graphe des débits : clic au milieu de la zone tracée ⇒ une image vers le milieu du fichier.
    await $("#tab-bitrate").click();
    await until("débits tracés", async () => (await $('[data-testid="br-plot"]').getAttribute("data-ready")) === "true", ANALYSIS_TIMEOUT_MS);
    // Pointeur amené puis clic, comme à la souris : le graphe lit la position du dernier déplacement.
    const over = $('[data-testid="br-plot"] .u-over');
    await browser.action("pointer").move({ origin: over }).move({ origin: over, x: 1, y: 0 }).down().up().perform();
    let middle = 3;
    await until("image choisie sur le graphe", async () => {
      middle = Number(await $('[data-testid="posbar-cursor"]').getAttribute("data-pres"));
      return middle !== 3;
    });
    expect(Math.abs(middle - frames / 2)).toBeLessThan(frames / 10);
    await everyViewAt(middle);
    // « Aller à » une image du dernier quart.
    const target = Math.floor((frames * 3) / 4);
    await goTo(target);
    await everyViewAt(target);
    // Rapport : double-clic sur une ligne située (la première), à une autre image.
    const rows = await reportRows();
    const index = rows.findIndex((r) => r.pres !== null && r.pres !== target);
    const pres = rows[index]?.pres;
    if (pres === undefined || pres === null) throw new Error(`aucune ligne située hors de l'image ${target} : ${JSON.stringify(rows)}`);
    await doubleClickRow(index);
    await everyViewAt(pres, { someMessage: true });
    await flatReport();
  });

  it("transport view of tr_cc shows 1.4 with the manifest count first occurrence and pid filter", async () => {
    covers("TS.TR.VIEW.01");
    const all = expected("tr_cc", "1.4");
    const onPid = expected("tr_cc", "1.4", FILTER_PID);
    const { pres } = await firstCcErrorRow();
    await chip("error", false);
    await $("#tab-transport").click();
    const cc = trRow("1.4");
    await until("ligne 1.4", () => cc.isExisting());
    expect(await cc.getAttribute("data-led")).toBe("err");
    expect(digits(await cc.$('[data-testid="tr-occ"]').getText())).toBe(String(all.length));
    expect(await firstPacket("1.4")).toBe(all[0]?.packet);
    // Première occurrence : son image, celle du message du même paquet au rapport, dans toutes les vues.
    await cc.$('[data-testid="tr-first"]').click();
    await everyViewAt(pres);
    // Filtre sur 0x0100 : seules les occurrences de ce PID restent.
    await $("#tab-transport").click();
    await $('[data-testid="tr-filter-pid"]').selectByAttribute("value", String(FILTER_PID));
    await until("occurrences de 0x0100", async () => digits(await cc.$('[data-testid="tr-occ"]').getText()) === String(onPid.length));
    expect(await firstPacket("1.4")).toBe(onPid[0]?.packet);
    await $('[data-testid="tr-filter-pid"]').selectByAttribute("value", "");
    await $("#tab-video").click();
  });

  it("transport view of tr_pcr shows 2.4 as a warning with the manifest count", async () => {
    covers("TS.TR.VIEW.01");
    const acc = expected("tr_pcr", "2.4");
    await dropOpen("tr_pcr.ts");
    await $("#tab-transport").click();
    const row = trRow("2.4");
    await until("ligne 2.4", () => row.isExisting());
    expect(await row.getAttribute("data-led")).toBe("warn");
    expect(digits(await row.$('[data-testid="tr-occ"]').getText())).toBe(String(acc.length));
    expect(await firstPacket("2.4")).toBe(acc[0]?.packet);
    await $("#tab-video").click();
  });

  it("mpts_3prog lists three pmts with their streams and shows frames of the second program video", async () => {
    covers("STRUCT.TREE.05");
    const mpts = manifestFile("mpts_3prog");
    expect(mpts.features).toContain("mpts");
    await dropOpen("mpts_3prog.ts");
    // Lignes de l'arbre dans l'ordre : programmes et, sous chacun, ses flux (niveau plus profond).
    const tree = await browser.execute(() =>
      [...document.querySelectorAll<HTMLElement>('[data-testid="tree-row"]')].map((r) => ({
        node: r.dataset["node"] ?? "",
        level: Number(r.getAttribute("aria-level")),
        label: r.querySelector('[data-testid="tree-label"]')?.textContent ?? "",
      })),
    );
    const programs = tree.flatMap((r, i) => {
      if (!r.node.startsWith("prog:") || r.node.includes("/")) return [];
      const end = tree.findIndex((s, j) => j > i && s.level <= r.level);
      const streams = tree.slice(i + 1, end < 0 ? undefined : end).filter((s) => s.node.startsWith("pid:"));
      return [{ node: r.node, streams }];
    });
    expect(programs.map((p) => p.node)).toEqual(["prog:1", "prog:2", "prog:3"]);
    for (const p of programs) expect({ program: p.node, streams: p.streams.length > 0 }).toEqual({ program: p.node, streams: true });
    const pids = programs.flatMap((p) => p.streams.map((s) => s.node));
    expect(new Set(pids).size).toBe(pids.length);
    // Vidéos distinctes (manifeste, `code_offsets`) : à l'ouverture, celle du 1er programme ; la
    // vidéo du 2e programme choisie montre ses images à elle (numéro décalé), jusqu'à la dernière.
    const [first = 0, second] = mpts.code_offsets;
    if (second === undefined || second === first) throw new Error(`vidéos de mpts_3prog non distinctes au manifeste : ${JSON.stringify(mpts.code_offsets)}`);
    await everyViewAt(0, { codeOffset: first });
    const video = programs[1]?.streams.find((s) => /^Vidéo/.test(s.label));
    if (video === undefined) throw new Error(`aucune vidéo sous le 2e programme : ${JSON.stringify(programs[1])}`);
    const pick = $(`[data-testid="tree-row"][data-node="${video.node}"]`);
    await pick.click();
    await until(`${video.node} sélectionné`, async () => (await pick.getAttribute("aria-selected")) === "true");
    await everyViewAt(0, { codeOffset: second });
    await goTo(mpts.frames - 1, second);
    await everyViewAt(mpts.frames - 1, { codeOffset: second });
    // Le panneau Données dit le PID de la vidéo choisie.
    await $("#data-tab-ts").click();
    const pid = Number(video.node.slice("pid:".length));
    await until(`PID ${pid} au panneau Données`, async () =>
      digits(await $('[data-testid="data-panel"] [data-testid="kv"][data-key="data-pid"] [data-testid="kv-text"]').getText()).includes(String(pid)),
    );
    await $("#data-tab-seq").click();
  });
});
