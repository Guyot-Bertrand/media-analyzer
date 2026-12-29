// Rapport sur le pont (vrai moteur, corpus généré) : colonnes de `tr_cc` et message global de
// `tts_h264`, état vide de `ts_ref` sur tout le panneau, compteur des erreurs et recherche « PCR »
// sur `tr_pcr`, groupe « × 4 » des erreurs 1.4 de `tr_cc` sur 0x0101, navigation par double-clic,
// exports CSV et texte (rapport, vue Débits), défilement jusqu'au dernier message de `tr_flood`.
// Analyses lancées dès la fin de l'indexation, sans sourdine (`report.mute_after = 0` : les
// 110 097 erreurs 1.4 de `tr_flood` sont toutes enregistrées).
// Les valeurs fixées par les critères (YAML, manifeste du corpus) sont écrites en dur.
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ReportGroups, ReportPage } from "@contract";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test, type AppPage } from "./fixtures";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n[report]\nmute_after = 0\n' });

// Fenêtre large : rapport affiché par défaut.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Texte, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const rows = (page: Page): Locator => page.getByTestId("report-row");
const cells = async (row: Locator): Promise<string[]> => (await row.getByRole("gridcell").allTextContents()).map(plain);

interface Shown {
  seq: number;
  kind: string;
  severity: string;
  cells: string[];
}

/** Lignes rendues, relevées d'un coup (rang, message, genre, gravité, cellules). */
function snapshot(page: Page): Promise<(Shown & { index: number; busy: boolean })[]> {
  return rows(page).evaluateAll((els) =>
    els.map((e) => {
      const el = e as HTMLElement;
      return {
        index: Number(el.getAttribute("aria-rowindex")),
        busy: el.getAttribute("aria-busy") === "true",
        seq: Number(el.dataset["seq"] ?? "-1"),
        kind: el.dataset["kind"] ?? "",
        severity: el.dataset["severity"] ?? "",
        cells: [...el.querySelectorAll('[role="gridcell"]')].map((c) => (c.textContent ?? "").replace(/[\u00a0\u202f]/g, " ")),
      };
    }),
  );
}

/**
 * Toutes les lignes de la liste (par rang), lues en la faisant défiler du début à la fin ; à chaque
 * position, attente des lignes de cette position, toutes lues.
 */
async function allRows(page: Page): Promise<Shown[]> {
  const scroller = page.getByTestId("report-scroller");
  const out = new Map<number, Shown>();
  let top = 0;
  for (;;) {
    const at = await scroller.evaluate((el, t) => {
      el.scrollTop = t;
      return { top: el.scrollTop, end: el.scrollTop + el.clientHeight >= el.scrollHeight - 1, step: Math.max(22, Math.floor(el.clientHeight / 2)) };
    }, top);
    // Première ligne de la position (22 px par ligne, liste courte : pas de mise à l'échelle).
    const first = Math.floor(at.top / 22) + 2;
    await expect
      .poll(async () => {
        const snap = await snapshot(page);
        return snap.length > 0 && snap[0]?.index === first && snap.every((r) => !r.busy);
      })
      .toBe(true);
    for (const r of await snapshot(page)) {
      if (!out.has(r.index)) out.set(r.index, { seq: r.seq, kind: r.kind, severity: r.severity, cells: r.cells });
    }
    if (at.end) break;
    top = at.top + at.step;
  }
  return [...out.entries()].sort((a, b) => a[0] - b[0]).map(([, v]) => v);
}

/** Lignes rendues toutes lues (aucune page en chargement). */
async function loaded(page: Page): Promise<void> {
  await expect(page.locator('[data-testid="report-row"][aria-busy="true"]')).toHaveCount(0);
}

/** Attend la fin des analyses d'après les compteurs attendus (erreurs, avertissements, infos). */
async function counted(page: Page, errors: string, warnings: string, infos: string): Promise<void> {
  const chip = (s: string): Locator => page.getByTestId(`report-chip-${s}`).locator(".rp-chip-n");
  await expect.poll(async () => [plain(await chip("error").textContent()), plain(await chip("warning").textContent()), plain(await chip("info").textContent())], {
    timeout: 60_000,
  }).toEqual([errors, warnings, infos]);
  // Analyses finies (messages enregistrés, ceux que l'export relit).
  await expect(page.getByTestId("report-view")).toHaveAttribute("data-running", "false", { timeout: 60_000 });
}

/** Ouvre `name` et attend ses compteurs. */
async function open(app: AppPage, name: string, errors: string, warnings: string, infos: string): Promise<void> {
  await app.openFile(name);
  await counted(app.page, errors, warnings, infos);
}

/** Paquets des six attendus 1.4 de `tr_cc` (manifeste) et images de ces paquets (relevées au moteur). */
const TR_CC_PACKETS = [5403, 16060, 21361, 21362, 21378, 31922];
const TR_CC_FRAMES = [50, 150, 200, 200, 200, 300];
const fr = (v: number): string => plain(new Intl.NumberFormat("fr").format(v));

test("tr_cc messages fill the six columns", async ({ app }) => {
  covers("RPT.TABLE.01");
  const { page } = app;
  await open(app, "tr_cc.ts", "6", "8", "0");
  await page.getByTestId("report-group").uncheck();
  await expect(page.getByTestId("report-total")).toHaveText(/^14 messages/);
  // Toutes les lignes ont leurs six colonnes renseignées.
  const all = await allRows(page);
  expect(all).toHaveLength(14);
  for (const r of all) {
    expect(r.cells).toHaveLength(6);
    for (const v of r.cells) expect(v.trim()).not.toBe("");
  }
  // Les six erreurs 1.4 du manifeste : Type, Famille, Sous-famille, Image, Position, Description.
  const got = all.filter((r) => r.severity === "error").map((r) => r.cells);
  expect(got.map((c) => c.slice(0, 5))).toEqual(
    TR_CC_PACKETS.map((p, k) => ["Erreur", "TR 101 290", "p1", fr(TR_CC_FRAMES[k] ?? -1), fr(p * 188)]),
  );
  for (const c of got) expect(c[5]).toMatch(/^Erreur de continuité \(1\.4\) : compteur/);
  // LED d'erreur de forme distincte.
  await page.getByTestId("report-chip-error").click();
  await expect(rows(page).first().locator('.led[data-state="err"]')).toHaveCount(1);
  await page.getByTestId("report-chip-error").click();

  // Message global de `tts_h264` : ni image ni position.
  await open(app, "tts_h264.ts", "0", "0", "1");
  await expect(rows(page)).toHaveCount(1);
  await loaded(page);
  const global = await cells(rows(page).first());
  expect(global.slice(0, 5)).toEqual(["Info", "TR 101 290", "p1", "—", "—"]);
  expect(global[5]).toMatch(/hors du périmètre de la TR 101 290/);
});

test("empty report state spans the whole report panel", async ({ app }) => {
  const { page } = app;
  // `ts_ref` : aucun message (relevé du moteur).
  await open(app, "ts_ref.ts", "0", "0", "0");
  const empty = page.getByTestId("report-empty");
  await expect(empty).toBeVisible();
  const outer = await empty.boundingBox();
  const inner = await empty.locator(".empty-state").boundingBox();
  expect(outer).not.toBeNull();
  expect(inner).not.toBeNull();
  // État centré dans tout le panneau, pas réduit à la largeur de son texte.
  expect(inner?.width).toBe(outer?.width);
  expect(inner?.height).toBe(outer?.height);
});

test("error counter and pcr search filter the report", async ({ app }) => {
  covers("RPT.FILTER.01");
  const { page } = app;
  await open(app, "tr_cc.ts", "6", "8", "0");
  await page.getByTestId("report-group").uncheck();
  await page.getByTestId("report-chip-error").click();
  await expect(page.getByTestId("report-chip-error")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("report-total")).toHaveText(/^6 messages/);
  await expect(rows(page)).toHaveCount(6);
  await loaded(page);
  expect(await rows(page).evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset["severity"]))).toEqual(
    Array(6).fill("error"),
  );
  // Second clic : tout le rapport.
  await page.getByTestId("report-chip-error").click();
  await expect(page.getByTestId("report-total")).toHaveText(/^14 messages/);
  expect(await allRows(page)).toHaveLength(14);

  // `tr_pcr` : 10 messages, dont 5 sans « PCR » (PTS, continuité, 1.4, et deux `buf-late`). Les deux erreurs
  // `buf-late` sont vraies : au paquet 31 915, le PCR saute de +1 s, saut annoncé (`discontinuity_indicator`), et les
  // DTS ne le suivent pas. L'image 300 (paquet 31 920) a un DTS déjà passé de 602 ms quand elle commence à arriver, et
  // toutes les suivantes restent en retard. Le paquet perdu en 37 581 coupe ce retard en deux épisodes. Les sauts non
  // annoncés (+500 ms, −200 ms) laissent la marge positive : ils n'accusent personne.
  await open(app, "tr_pcr.ts", "3", "7", "0");
  const before = await allRows(page);
  expect(before).toHaveLength(10);
  await page.getByTestId("report-search").fill("PCR");
  await expect(page.getByTestId("report-total")).toHaveText(/^5 messages/);
  const found = await allRows(page);
  expect(found).toHaveLength(5);
  for (const r of found) expect(r.cells[5]).toContain("PCR");
  // Les cinq autres n'en parlent pas.
  const kept = new Set(found.map((r) => r.seq));
  const others = before.filter((r) => !kept.has(r.seq));
  expect(others).toHaveLength(5);
  for (const r of others) expect(r.cells[5]?.toUpperCase()).not.toContain("PCR");
});

// Question 14 (2026-12-20) : chaque filtre du rapport. Sur `tr_cc` : 14 messages (total validé par
// le porteur) dont les 6 erreurs 1.4 de famille TR 101 290, une par `[[file.expect]]` du manifeste
// (paquets 5 403, 16 060, 21 361, 21 362, 21 378, 31 922) ; d'où 14 - 6 = 8 avertissements de
// famille Transport. Dérivation des 6 « continuity » : une rupture de continuité par injection du
// manifeste (`[[file.inject]]` : drop 0x101, dup, dup x2, swap, discontinuity, drop 0x100 = 6) ;
// d'où 8 - 6 = 2 messages de sous-famille « tracks » (resynchronisations audio). Ces 2 ne se
// dérivent d'aucune source indépendante (le manifeste n'attend rien sur les pistes) : c'est le
// reste de la soustraction, donc le moteur reste seul garant de leur nature. Puis les infos de
// `h264_720p_closed`.
test("warning and info counters, family and sub family filter the report", async ({ app }) => {
  covers("RPT.FILTER.01");
  const { page } = app;
  await open(app, "tr_cc.ts", "6", "8", "0");
  await page.getByTestId("report-group").uncheck();
  // Compteur des avertissements : ses 8 avertissements seuls.
  await page.getByTestId("report-chip-warning").click();
  await expect(page.getByTestId("report-chip-warning")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("report-total")).toHaveText(/^8 messages/);
  const warnings = await allRows(page);
  expect(warnings).toHaveLength(8);
  expect(warnings.every((r) => r.severity === "warning" && r.cells[0] === "Avert.")).toBe(true);
  await page.getByTestId("report-chip-warning").click();
  await expect(page.getByTestId("report-total")).toHaveText(/^14 messages/);

  // Famille : Transport ne laisse que les 8 avertissements de cette famille ; TR 101 290 les 6 erreurs.
  const family = page.getByTestId("report-family");
  await family.selectOption("transport");
  await expect(page.getByTestId("report-total")).toHaveText(/^8 messages/);
  const transport = await allRows(page);
  expect(transport).toHaveLength(8);
  expect(transport.every((r) => r.cells[1] === "Transport")).toBe(true);
  await family.selectOption("tr101290");
  await expect(page.getByTestId("report-total")).toHaveText(/^6 messages/);
  const tr = await allRows(page);
  expect(tr).toHaveLength(6);
  expect(tr.every((r) => r.cells[1] === "TR 101 290" && r.severity === "error")).toBe(true);
  await family.selectOption("");
  await expect(page.getByTestId("report-total")).toHaveText(/^14 messages/);

  // Sous-famille : « tracks » ne laisse que les 2 messages de cette sous-famille, pas les 6
  // « continuity » de la même famille.
  const sub = page.getByTestId("report-subfamily");
  await sub.fill("tracks");
  await expect(page.getByTestId("report-total")).toHaveText(/^2 messages/);
  const tracks = await allRows(page);
  expect(tracks).toHaveLength(2);
  expect(tracks.every((r) => r.cells[1] === "Transport" && r.cells[2] === "tracks")).toBe(true);
  await sub.fill("continuity");
  await expect(page.getByTestId("report-total")).toHaveText(/^6 messages/);
  const continuity = await allRows(page);
  expect(continuity).toHaveLength(6);
  expect(continuity.every((r) => r.cells[2] === "continuity")).toBe(true);
  await sub.fill("");
  await expect(page.getByTestId("report-total")).toHaveText(/^14 messages/);

  // Compteur des infos, sur un fichier qui en a parmi d'autres messages.
  await app.openFile("h264_720p_closed.ts");
  const chip = (s: string): Locator => page.getByTestId(`report-chip-${s}`).locator(".rp-chip-n");
  await expect(page.getByTestId("report-view")).toHaveAttribute("data-running", "false", { timeout: 60_000 });
  await expect.poll(async () => Number(plain(await chip("info").textContent()).replace(/\s/g, ""))).toBeGreaterThan(0);
  const infos = Number(plain(await chip("info").textContent()).replace(/\s/g, ""));
  const others = Number(plain(await chip("warning").textContent()).replace(/\s/g, ""));
  expect(others).toBeGreaterThan(0);
  await page.getByTestId("report-chip-info").click();
  await expect(page.getByTestId("report-chip-info")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("report-total")).toHaveText(new RegExp(`^${infos} messages?`));
  const shown = await allRows(page);
  expect(shown).toHaveLength(infos);
  expect(shown.every((r) => r.severity === "info" && r.cells[0] === "Info")).toBe(true);
});

test("repeated continuity errors form an expandable group", async ({ app, engine }) => {
  covers("RPT.GROUP.01");
  const { page } = app;
  await open(app, "tr_cc.ts", "6", "8", "0");
  await expect(page.getByTestId("report-group")).toBeChecked();
  // Six groupes ; celui des erreurs 1.4 « compteur attendu » sur 0x0101 compte 4 messages.
  const heads = page.locator('[data-testid="report-row"][data-kind="head"]');
  await expect(heads).toHaveCount(6);
  const ccHeads = heads.filter({ hasText: /Erreur de continuité \(1\.4\)\s:\scompteur attendu/ });
  await expect(ccHeads).toHaveCount(2);
  const four = ccHeads.filter({ has: page.getByTestId("report-group-count") });
  await expect(four).toHaveCount(1);
  await expect(four.getByTestId("report-group-count")).toHaveText("× 4");
  // Le groupe « × 4 » est celui de (tr-cc-error, 0x0101) pour le moteur.
  const groups = engine.of("report_groups").at(-1)?.value as ReportGroups | undefined;
  expect(groups?.groups.filter((g) => g.total === 4).map((g) => [g.id, g.pid])).toEqual([["tr-cc-error", 0x0101]]);
  // Le doublon du paquet 16 060 a son propre groupe, d'un seul message.
  const dup = heads.filter({ hasText: /compteur \d+ répété/ });
  await expect(dup.getByTestId("report-group-count")).toHaveCount(0);
  // Déplié : quatre lignes, les erreurs 1.4 sur 0x0101.
  await four.getByTestId("report-group-toggle").click();
  const members = page.locator('[data-testid="report-row"][data-kind="member"]');
  await expect(members).toHaveCount(4);
  await loaded(page);
  for (const m of await members.all()) {
    expect((await cells(m))[5]).toMatch(/^Erreur de continuité \(1\.4\) : compteur attendu/);
  }
  // Regroupement désactivé : quatorze lignes, aucun groupe.
  await page.getByTestId("report-group").uncheck();
  const flat = await allRows(page);
  expect(flat).toHaveLength(14);
  expect(flat.every((r) => r.kind === "row")).toBe(true);
});

test("double click on the first 1.4 error of tr_cc syncs every view", async ({ app }) => {
  covers("RPT.NAV.01");
  const { page } = app;
  await open(app, "tr_cc.ts", "6", "8", "0");
  await page.getByTestId("report-group").uncheck();
  await page.getByTestId("report-chip-error").click();
  // Première erreur 1.4 : paquet 5 403 du manifeste, image 50.
  // Liste neuve (filtre changé) : sa première page est relue avant d'être lue ici.
  const first = rows(page).first();
  await expect.poll(async () => (await cells(first))[4]).toBe(fr(5403 * 188));
  await first.dblclick();
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", "50");
  await expect(page.getByTestId("video-info")).toContainText("Prés. 50");
  await expect(page.locator('[data-testid="thumb"][data-pres="50"]')).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("data-panel").locator('[data-testid="kv"][data-key="data-pres"]').getByTestId("kv-text")).toHaveText("50");
});

/** Exporte le rapport (filtre de l'écran) dans `path`, au format `format`, et attend la fin. */
async function exportTo(page: Page, path: string, format: "csv" | "text"): Promise<string> {
  await page.getByTestId("report-export").click();
  const dialog = page.getByTestId("export-dialog");
  await expect(dialog).toBeVisible();
  await page.getByTestId(`export-format-${format}`).check();
  await page.getByTestId("export-path").fill(path);
  await page.getByTestId("export-start").click();
  await expect(dialog).toHaveAttribute("data-state", "done");
  await page.getByTestId("export-close").click();
  await expect(dialog).toHaveCount(0);
  return readFileSync(path, "utf8");
}

const CSV_HEADER = "seq,run,severity,family,sub_family,video,decode_idx,offset,pid,packet,program,arrival_s,id,params,arrival_source";

/**
 * CSV des six erreurs de `tr_cc` relevé au moteur par le pont (les paquets sont ceux du manifeste) :
 * le même quelle que soit la langue de l'interface. Le numéro d'analyse (`run`) est masqué : il dépend de l'ordre où
 * les analyses de l'ouverture se rangent, que rien ne fixe.
 */
const TR_CC_ERRORS_CSV = [
  CSV_HEADER,
  "8,-,error,tr101290,p1,256,50,1015764,257,5403,1,2.030024000,tr-cc-error,expected=4;got=5,",
  "9,-,error,tr101290,p1,256,150,3019280,257,16060,1,6.037056000,tr-cc-duplicate,cc=10,",
  "10,-,error,tr101290,p1,256,200,4015868,257,21361,1,8.030232000,tr-cc-error,expected=2;got=3,",
  "11,-,error,tr101290,p1,256,200,4016056,257,21362,1,8.030608000,tr-cc-error,expected=4;got=2,",
  "12,-,error,tr101290,p1,256,200,4019064,257,21378,1,8.036624000,tr-cc-error,expected=3;got=4,",
  "13,-,error,tr101290,p1,256,300,6001336,256,31922,1,12.001168000,tr-cc-error,expected=0;got=1,",
  "",
].join("\n");

/** Lecture CSV (RFC 4180 : champs entre guillemets, guillemets doublés, virgules et sauts de ligne cités). */
function parseCsv(csv: string): string[][] {
  const out: string[][] = [];
  let row: string[] = [];
  let field = "";
  let quoted = false;
  for (let i = 0; i < csv.length; i++) {
    const c = csv[i];
    if (quoted) {
      if (c === '"' && csv[i + 1] === '"') {
        field += '"';
        i++;
      } else if (c === '"') quoted = false;
      else field += c;
    } else if (c === '"') quoted = true;
    else if (c === ",") {
      row.push(field);
      field = "";
    } else if (c === "\n") {
      row.push(field);
      out.push(row);
      row = [];
      field = "";
    } else field += c;
  }
  expect(quoted).toBe(false);
  if (field !== "" || row.length > 0) out.push([...row, field]);
  return out;
}

/** CSV des erreurs de `tr_cc` : une ligne par message, nombres au point décimal. */
function checkCsv(csv: string): void {
  // Aucun champ du corpus n'est cité : le CSV est lu comme un CSV, non découpé aux virgules.
  const lines = parseCsv(csv);
  expect(lines[0]?.join(",")).toBe(CSV_HEADER);
  expect(lines).toHaveLength(1 + 6);
  for (const f of lines.slice(1)) {
    // Quinze colonnes (`arrival_source` ajoutée en dernier, RPT.ARRIVAL.01) : aucune virgule
    // décimale n'a coupé un champ ; 1.4 ne dépend pas de l'heure d'arrivée, la dernière est vide.
    expect(f).toHaveLength(15);
    expect(f[14]).toBe("");
    expect(f[2]).toBe("error");
    expect(f[3]).toBe("tr101290");
    expect(f[11]).toMatch(/^\d+\.\d{9}$/);
  }
  expect(lines.slice(1).map((f) => Number(f[9]))).toEqual(TR_CC_PACKETS);
  expect(csv).toMatch(/^\d+,\d+,error,tr101290,/m);
  expect(csv.replace(/^(\d+),\d+,/gm, "$1,-,")).toBe(TR_CC_ERRORS_CSV);
}

test("csv export keeps decimal points and text export follows the language", async ({ app }) => {
  covers("RPT.EXPORT.01");
  const { page } = app;
  const dir = mkdtempSync(join(tmpdir(), "ma-report-export-"));
  try {
    await open(app, "tr_cc.ts", "6", "8", "0");
    await page.getByTestId("report-group").uncheck();
    await page.getByTestId("report-chip-error").click();
    const csv = await exportTo(page, join(dir, "erreurs.csv"), "csv");
    checkCsv(csv);
    const text = plain(await exportTo(page, join(dir, "erreurs.txt"), "text")).trimEnd().split("\n");
    // Cinq lignes d'en-tête (la 5e : heure d'arrivée estimée, TS), ce que le timing et les buffers n'ont pas
    // contrôlé, une ligne vide, les six colonnes, une ligne par message.
    expect(text[4]).toBe("Heure d'arrivée : estimée d'après les PCR");
    expect(text[5]).toBe("Contrôle des buffers : pas fait (il se lance à la demande)");
    const table = text.indexOf("");
    const parts = text.slice(6, table);
    expect(parts.length).toBeGreaterThan(0);
    for (const line of parts) {
      expect(line).toMatch(/^Jugé en partie : /);
      // Des noms, pas les identifiants des règles.
      expect(line).not.toMatch(/\b(tim|buf)-/);
    }
    expect(text[table + 1]).toBe("Type\tFamille\tSous-famille\tImage\tPosition\tDescription");
    expect(text).toHaveLength(table + 2 + 6);
    for (const line of text.slice(table + 2)) expect(line).toMatch(/^Erreur\tTR 101 290\tp1\t\d+\t\d+\tErreur de continuité \(1\.4\)/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test.describe("english interface", () => {
  test.use({ locale: "en-US" });

  test("english text export and the same csv", async ({ app }) => {
    covers("RPT.EXPORT.01");
    const { page } = app;
    const dir = mkdtempSync(join(tmpdir(), "ma-report-export-"));
    try {
      await open(app, "tr_cc.ts", "6", "8", "0");
      await page.getByTestId("report-group").uncheck();
      await page.getByTestId("report-chip-error").click();
      const csv = await exportTo(page, join(dir, "errors.csv"), "csv");
      // Octet pour octet le CSV relevé (le même qu'en français).
      checkCsv(csv);
      const text = plain(await exportTo(page, join(dir, "errors.txt"), "text")).trimEnd().split("\n");
      expect(text[4]).toBe("Arrival time: estimated from the PCRs");
      const table = text.indexOf("");
      expect(text[table + 1]).toBe("Type\tFamily\tSubfamily\tFrame\tPosition\tDescription");
      for (const line of text.slice(table + 2)) expect(line).toMatch(/^Error\tTR 101 290\tp1\t\d+\t\d+\tContinuity count error \(1\.4\)/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

test("bitrate view csv export starts with its columns", async ({ app }) => {
  covers("RPT.EXPORT.01");
  const { page } = app;
  const dir = mkdtempSync(join(tmpdir(), "ma-view-export-"));
  try {
    await open(app, "tr_cc.ts", "6", "8", "0");
    // Vue Vidéo : rien à exporter, le bouton est inactif.
    const button = page.getByTestId("toolbar-export");
    await expect(page.getByTestId("view")).toHaveAttribute("data-tab", "video");
    await expect(button).toHaveAttribute("aria-disabled", "true");
    await page.locator("#tab-bitrate").click();
    await expect(button).not.toHaveAttribute("aria-disabled", "true");
    await button.click();
    await page.getByRole("menuitem", { name: "Vue Débits…" }).click();
    const dialog = page.getByTestId("export-dialog");
    await expect(page.getByTestId("export-scope")).toHaveText(/fenêtre de 1\s000 ms/);
    await page.getByTestId("export-format-csv").check();
    const path = join(dir, "debits.csv");
    await page.getByTestId("export-path").fill(path);
    await page.getByTestId("export-start").click();
    await expect(dialog).toHaveAttribute("data-state", "done");
    const lines = readFileSync(path, "utf8").split("\n");
    expect(lines[0]).toBe("pid,packets,share,mean_bps,min_bps,max_bps");
    // Le multiplex d'abord (PID vide, part 1), puis un PID par ligne.
    expect(lines[1]).toMatch(/^,\d+,1\.000000,/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("tr_flood report scrolls to its last message", async ({ app, engine }) => {
  covers("RPT.SCALE.01");
  const { page } = app;
  // 110 097 erreurs 1.4 (manifeste) et autant de ruptures de continuité relevées par l'index.
  await open(app, "tr_flood.ts", "110 097", "110 097", "0");
  await page.getByTestId("report-group").uncheck();
  await expect(page.getByTestId("report-total")).toHaveText(/^220\s194 messages/);
  await expect(rows(page).first()).toHaveAttribute("data-seq", /\d+/);
  const grid = page.getByTestId("report-table");
  await grid.focus();
  await page.keyboard.press("End");
  // Dernière ligne (rang 220 193) rendue, lue par la page alignée du dernier rang.
  const lastRow = page.locator('[data-testid="report-row"][aria-rowindex="220195"]');
  await expect(lastRow).toHaveAttribute("data-seq", /\d+/);
  const lastPage = engine
    .of("report_page")
    .find((r) => (r.request as { from: { type: string; row?: number } }).from.row === 220_000);
  expect(lastPage).toBeDefined();
  const pageRows = (lastPage?.value as ReportPage).rows;
  expect(pageRows).toHaveLength(194);
  await expect(lastRow).toHaveAttribute("data-seq", String(pageRows.at(-1)?.seq));
  expect(await grid.getAttribute("aria-activedescendant")).toBe(await lastRow.getAttribute("id"));
  // Le DOM reste borné.
  expect(await rows(page).count()).toBeLessThan(100);
  // Défilement de la barre jusqu'en bas : même dernière ligne.
  await grid.press("Home");
  await page.getByTestId("report-scroller").evaluate((el) => {
    el.scrollTop = el.scrollHeight;
  });
  await expect(lastRow).toBeVisible();
});
