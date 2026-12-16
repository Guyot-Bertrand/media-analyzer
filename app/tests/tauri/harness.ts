// Outils des tests bout en bout de la fenêtre Tauri : environnement de la session (préparé par
// `beforeSession` de `wdio.conf.ts`), appels des commandes de l'adaptateur, lecture du numéro
// d'image incrusté dans les pixels du canvas, attentes qui disent l'état de la page en cas d'échec.
// Corpus généré (`corpus/manifest.toml`) : numéro de présentation sur 16 bits, 16 blocs de W/16 sur
// une bande de H/24 en haut de l'image, bit 0 à gauche, blanc = 1, `code_modulo` 65 536.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { $, browser } from "@wdio/globals";

/** Variable d'environnement qui porte [`E2eEnv`] du `beforeSession` aux tests (même processus). */
export const E2E_ENV = "MA_E2E_SESSION";

/** Environnement de la session (une instance de l'application par fichier de test). */
export interface E2eEnv {
  /** Dossier temporaire de la session (retiré après elle). */
  root: string;
  /** `MA_WORK_DIR` de l'instance. */
  workDir: string;
  /** Journal `MA_TEST_LOG` (une ligne JSON par chemin reçu et par événement du moteur). */
  log: string;
  /** Code de sortie de l'application, écrit par l'enveloppe à sa fin. */
  exitFile: string;
  /** Fichier passé à la commande, `null` sans fichier. */
  file: string | null;
  /** Fichier rendu par le dialogue d'ouverture (`MA_TEST_DIALOG`), `null` sinon. */
  dialog: string | null;
  /** Dossier du corpus généré. */
  corpus: string;
}

export function session(): E2eEnv {
  const raw = process.env[E2E_ENV];
  if (raw === undefined) throw new Error(`${E2E_ENV} absent : lancer par npm run e2e:tauri`);
  return JSON.parse(raw) as E2eEnv;
}

/** Lignes du journal `MA_TEST_LOG` lues jusqu'ici. */
export function testLog(): Record<string, unknown>[] {
  const { log } = session();
  if (!existsSync(log)) return [];
  return readFileSync(log, "utf8")
    .split("\n")
    .filter((l) => l.trim() !== "")
    .map((l) => JSON.parse(l) as Record<string, unknown>);
}

/**
 * Attend que l'interface soit abonnée aux fichiers (dépôt, 2e commande) : ligne `files_ready`
 * du journal, écrite par `take_initial_path`, que l'interface appelle après ses abonnements. Un
 * dépôt injecté avant serait perdu.
 */
export async function waitFilesReady(timeout = 60_000): Promise<void> {
  await until("interface abonnée aux fichiers (files_ready ; binaire construit sans la feature test-hooks ?)", () => Promise.resolve(testLog().some((l) => l["event"] === "files_ready")), timeout);
}

/** PID des instances qui ont des fichiers dans le dossier de travail (`ma-<pid>-…`). */
export function instancePids(): string[] {
  const names = readdirSync(session().workDir);
  return [...new Set(names.map((n) => /^ma-(\d+)-/.exec(n)?.[1]).filter((p): p is string => p !== undefined))];
}

/** Texte de la page, pour les messages d'échec. */
async function pageText(): Promise<string> {
  try {
    return (await $("body").getText()).slice(0, 2_000);
  } catch (e) {
    return `(page illisible : ${String(e)})`;
  }
}

/** Attend `cond` ; en cas d'échec, le message contient `what` et l'état de la page. */
export async function until(what: string, cond: () => Promise<boolean>, timeout = 30_000): Promise<void> {
  try {
    await browser.waitUntil(cond, { timeout, interval: 50 });
  } catch {
    throw new Error(`attendu : ${what} ; page : ${await pageText()}`);
  }
}

/** Appel d'une commande de l'adaptateur (`window.__TAURI_INTERNALS__.invoke`), résultat rendu. */
export async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const out = await browser.execute(
    async (c: string, a: Record<string, unknown>) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke(cmd: string, args: Record<string, unknown>): Promise<unknown> };
      };
      try {
        return { ok: true, value: await w.__TAURI_INTERNALS__.invoke(c, a) };
      } catch (e) {
        return { ok: false, value: JSON.stringify(e) };
      }
    },
    cmd,
    args,
  );
  if (!out.ok) throw new Error(`${cmd} : ${String(out.value)}`);
  return out.value as T;
}

/** Index de présentation de l'image affichée (`video-info`), `null` sans image. */
export async function shownPres(): Promise<number | null> {
  const info = $('[data-testid="video-info"]');
  if (!(await info.isExisting())) return null;
  const v = await info.getAttribute("data-pres");
  return v === null ? null : Number(v);
}

/**
 * Numéro incrusté de l'image dessinée, lu sur les pixels du canvas WebGL2 de la vue (image
 * « Ajustée » : le canvas couvre l'image entière) ; `null` si le canvas n'est pas lisible ou s'il
 * ne porte pas d'image : une ligne du milieu, sous la bande, doit avoir plusieurs teintes (un
 * canvas noir, effacé ou uni lirait sinon le code 0, celui de l'image 0).
 */
export function shownCode(): Promise<number | null> {
  return browser.execute(() => {
    const c = document.querySelector('[data-testid="video-canvas"]');
    if (!(c instanceof HTMLCanvasElement)) return null;
    const gl = c.getContext("webgl2");
    if (gl === null) return null;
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
  });
}

/** Appels de `console.error` de la page relevés par le crochet de test (`__maConsoleErrors`). */
export function consoleErrors(): Promise<string[]> {
  return browser.execute(() => {
    const seen = (window as unknown as { __maConsoleErrors?: string[] }).__maConsoleErrors;
    return seen === undefined ? ["__maConsoleErrors absent : binaire construit sans test-hooks ?"] : [...seen];
  });
}

/** Échoue si la page a écrit sur `console.error` (contrainte globale des tests). */
export async function assertNoConsoleErrors(): Promise<void> {
  const seen = await consoleErrors();
  if (seen.length > 0) throw new Error(`console.error dans la page : ${JSON.stringify(seen)}`);
}

/** À appeler dans un `describe` : chaque test échoue (crochet « after each ») si la page a écrit sur `console.error`. */
export function guardConsole(): void {
  afterEach(async () => {
    await assertNoConsoleErrors();
  });
}

/** Attend que l'image `pres` soit annoncée par la vue et que ses pixels portent son numéro. */
export async function waitFrame(pres: number, timeout = 30_000): Promise<void> {
  let last: [number | null, number | null] = [null, null];
  try {
    await browser.waitUntil(
      async () => {
        last = [await shownPres(), await shownCode()];
        return last[0] === pres && last[1] === pres % 65_536;
      },
      { timeout, interval: 50 },
    );
  } catch {
    throw new Error(`image ${pres} non affichée (vue : ${last[0]}, pixels : ${last[1]}) ; page : ${await pageText()}`);
  }
}

/** Chemin du fichier ouvert d'après la barre de titre (dossier puis nom), `null` sans fichier. */
export function titlePath(): Promise<string | null> {
  return browser.execute(() => {
    const name = document.querySelector(".titlebar-file-name");
    if (name === null) return null;
    return `${document.querySelector(".titlebar-file-dir")?.textContent ?? ""}${name.textContent ?? ""}`;
  });
}

/** Écran principal affiché sur `path` (chemin complet dans la barre de titre). */
export async function waitOpened(path: string, timeout = 60_000): Promise<void> {
  await until(`fichier ouvert : ${path}`, async () => (await titlePath()) === path, timeout);
}

/** Saut par « Aller à » (clic dans le champ, texte remplacé au clavier, Entrée), puis image `pres` vérifiée sur les pixels. */
export async function goTo(pres: number): Promise<void> {
  await $('[data-testid="goto-input"]').click();
  await browser.keys(["Control", "a"]);
  // Une touche par action : WebKitWebDriver perd la 2e de deux touches identiques dans une même suite (« 88 » → « 8 »).
  for (const key of [...String(pres), "Enter"]) await browser.keys(key);
  await waitFrame(pres);
}

/** `count` pas (flèche droite ou gauche) depuis l'image `from`, chaque image vérifiée sur les pixels. */
export async function steps(key: "ArrowRight" | "ArrowLeft", from: number, count: number): Promise<void> {
  // Raccourcis de l'écran principal : le focus quitte le champ « Aller à ».
  await browser.execute(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  });
  const delta = key === "ArrowRight" ? 1 : -1;
  for (let i = 1; i <= count; i++) {
    await browser.keys(key);
    await waitFrame(from + i * delta);
  }
}
