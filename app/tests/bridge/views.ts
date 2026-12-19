// Lecture des vues sur l'image courante, commune au pont (Playwright) et à la fenêtre Tauri
// (WebdriverIO) : numéro incrusté de l'image dessinée (pixels du canvas WebGL2 de la vue Vidéo) et
// image que montre chaque vue (vignettes, barre de position, panneau Données, rapport, vues Vidéo et
// Syntaxe). Comme les sondes de `probes.ts`, les fonctions de page sont autonomes (sérialisées par
// `page.evaluate` ou `browser.execute`, elles ne lisent rien du module) et prennent une seule
// chaîne ; les parcours passent par un `SweepDriver`. Aucun import de Playwright ni de WebdriverIO.
//
// Corpus généré (`corpus/manifest.toml`) : numéro de présentation sur 16 bits, 16 blocs de W/16 sur
// une bande de H/24 en haut de l'image, bit 0 à gauche, blanc = 1, `code_modulo` 65 536.
import type { SweepDriver } from "./probes";

/** Canvas de la vue Vidéo. */
export const VIDEO_CANVAS = '[data-testid="video-canvas"]';

/** Valeur incrustée de l'image `pres` (`code_modulo` du corpus généré). */
export const codeOf = (pres: number): number => pres % 65_536;

/**
 * Numéro incrusté de l'image dessinée dans le canvas WebGL2 `selector` (image « Ajustée » : le
 * canvas couvre l'image entière) ; `null` si le canvas n'est pas lisible ou s'il ne porte pas
 * d'image : une ligne du milieu, sous la bande, doit avoir plusieurs teintes (un canvas noir,
 * effacé ou uni lirait sinon le code 0, celui de l'image 0).
 *
 * `clearFirst` (garde de l'oracle) : le canvas est effacé en noir juste avant la lecture, dans le
 * même script, sans laisser l'application redessiner entre les deux (Tâche 17c : effacé par un
 * premier script, il était redessiné avant la lecture par le second, sous charge).
 */
export function frameCode(selector: string, clearFirst = false): number | null {
  const c = document.querySelector(selector);
  if (!(c instanceof HTMLCanvasElement)) return null;
  const gl = c.getContext("webgl2");
  if (gl === null) return null;
  if (clearFirst) {
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
  }
  const w = gl.drawingBufferWidth;
  const h = gl.drawingBufferHeight;
  if (w === 0 || h === 0) return null;
  const row = new Uint8Array(w * 4);
  // Contenu de l'image : ligne du milieu (lignes comptées depuis le bas par readPixels).
  gl.readPixels(0, h >> 1, w, 1, gl.RGBA, gl.UNSIGNED_BYTE, row);
  const tints = new Set<string>();
  for (let i = 0; i < row.length; i += 4) tints.add(`${row[i]},${row[i + 1]},${row[i + 2]}`);
  if (tints.size < 2) return null;
  // Centre de la bande (H/24 de haut).
  gl.readPixels(0, h - 1 - Math.floor(h / 48), w, 1, gl.RGBA, gl.UNSIGNED_BYTE, row);
  let code = 0;
  for (let i = 0; i < 16; i++) {
    const x = Math.floor(((i + 0.5) * w) / 16);
    if ((row[x * 4] ?? 0) >= 128) code |= 1 << i;
  }
  return code;
}

/** Image montrée par chaque vue présente (`null` : vue absente, onglet non affiché ou sans image). */
export interface ViewsState {
  /** Vignette sélectionnée. */
  thumb: number | null;
  /** Curseur de la barre de position. */
  cursor: number | null;
  /** Index de présentation du panneau Données. */
  data: number | null;
  /** Vue Vidéo. */
  video: number | null;
  /** Vue Syntaxe. */
  syntax: number | null;
  /** Images des lignes rendues du rapport marquées courantes (`data-current`). */
  reportCurrent: (number | null)[];
  /** Images des lignes rendues du rapport (situées). */
  reportRows: number[];
}

/** Lit l'image de chaque vue. */
export function viewsState(): ViewsState {
  const num = (v: string | null | undefined): number | null => {
    const t = (v ?? "").replace(/[\s\u00a0\u202f]/g, "");
    return t === "" || Number.isNaN(Number(t)) ? null : Number(t);
  };
  const attr = (selector: string, name: string): number | null => num(document.querySelector(selector)?.getAttribute(name));
  const rows = [...document.querySelectorAll<HTMLElement>('[data-testid="report-row"]')];
  return {
    thumb: attr('[data-testid="thumb"][aria-selected="true"]', "data-pres"),
    cursor: attr('[data-testid="posbar-cursor"]', "data-pres"),
    data: num(document.querySelector('[data-testid="data-panel"] [data-testid="kv"][data-key="data-pres"] [data-testid="kv-text"]')?.textContent),
    video: attr('[data-testid="video-info"]', "data-pres"),
    syntax: attr('[data-testid="syntax-sub-au"]', "data-pres"),
    reportCurrent: rows.filter((r) => r.dataset["current"] === "true").map((r) => num(r.dataset["pres"])),
    reportRows: rows.map((r) => num(r.dataset["pres"])).filter((p): p is number => p !== null),
  };
}

/** Lignes du rapport rendues sur l'image `pres`, d'après un relevé des vues. */
export const reportRowsAt = (s: ViewsState, pres: number): number => s.reportRows.filter((p) => p === pres).length;

/**
 * Vrai si, dans `s`, vignettes, barre de position, panneau Données et rapport sont sur l'image
 * `pres` : les lignes marquées courantes sont exactement les lignes rendues de cette image.
 */
export function panelsAt(s: ViewsState, pres: number): boolean {
  return (
    s.thumb === pres &&
    s.cursor === pres &&
    s.data === pres &&
    s.reportCurrent.every((p) => p === pres) &&
    s.reportCurrent.length === reportRowsAt(s, pres)
  );
}

/** Ce que `everyViewAt` vérifie en plus des vues. */
export interface ViewsExpect {
  /** Nombre exact de lignes du rapport rendues sur l'image (toutes marquées courantes). */
  messages?: number;
  /** Au moins une ligne du rapport rendue sur l'image (et marquée courante). */
  someMessage?: boolean;
  /** Décalage du numéro incrusté de la vidéo montrée (`code_offsets` du manifeste ; 0 par défaut). */
  codeOffset?: number;
}

/**
 * Attend que toutes les vues soient sur l'image `pres` : vignettes, barre de position, panneau
 * Données et rapport, puis la vue Vidéo (image annoncée et numéro incrusté de ses pixels,
 * `(pres + codeOffset) mod 65 536`) et la vue Syntaxe ; rend l'écran sur la vue Vidéo. L'échec
 * dit l'état des vues et l'erreur d'origine.
 */
export async function everyViewAt(d: SweepDriver, pres: number, want: ViewsExpect = {}): Promise<void> {
  const expectedCode = codeOf(pres + (want.codeOffset ?? 0));
  let last: ViewsState | null = null;
  let code: number | null = null;
  const wait = async (what: string, cond: (s: ViewsState) => boolean, pixels = false): Promise<void> => {
    try {
      await d.until(what, async () => {
        last = await d.run(viewsState, "");
        code = pixels ? await d.run(frameCode, VIDEO_CANVAS) : null;
        return cond(last) && (!pixels || code === expectedCode);
      });
    } catch (e) {
      const seen = `vues : ${JSON.stringify(last)}${pixels ? `, pixels : ${code} (attendus ${expectedCode})` : ""}`;
      throw new Error(`attendu : ${what} ; ${seen} ; origine : ${e instanceof Error ? e.message : String(e)}`, { cause: e });
    }
  };
  const report = (s: ViewsState): boolean => {
    const n = reportRowsAt(s, pres);
    return (want.messages === undefined || n === want.messages) && (want.someMessage !== true || n > 0);
  };
  await wait(`vignettes, position, données et rapport sur l'image ${pres}`, (s) => panelsAt(s, pres) && report(s));
  await d.click("#tab-video");
  await wait(`vue Vidéo sur l'image ${pres}`, (s) => s.video === pres, true);
  await d.click("#tab-syntax");
  await wait(`vue Syntaxe sur l'image ${pres}`, (s) => s.syntax === pres);
  await d.click("#tab-video");
  await wait(`vue Vidéo de retour sur l'image ${pres}`, (s) => s.video === pres, true);
}
