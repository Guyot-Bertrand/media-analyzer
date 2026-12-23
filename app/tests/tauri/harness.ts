// Outils des tests bout en bout de la fenêtre Tauri : environnement de la session (préparé par
// `beforeSession` de `wdio.conf.ts`), appels des commandes de l'adaptateur, lecture du numéro
// d'image incrusté dans les pixels du canvas (lecture commune au pont, `tests/bridge/views.ts`),
// attentes qui disent l'état de la page en cas d'échec, relance de l'application dans un autre
// environnement (`relaunch`).
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { $, browser } from "@wdio/globals";
import { parseTestLog } from "../../src/test/testLog";
import { VIDEO_CANVAS, codeOf, frameCode } from "../bridge/views";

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
  /** Fichier à ouvrir par la fenêtre d'ouverture (`openByDialog`), `null` sinon. */
  dialog: string | null;
  /** Dossier du corpus généré. */
  corpus: string;
  /** Binaire de l'application (`$MA_E2E_BIN`), pour les instances lancées par un test. */
  bin: string;
  /** Interface servie à l'instance de la session (`--static`). */
  ui: string;
}

/** Argument de l'enveloppe qui pose une variable d'environnement de l'application (`--e2e-env NOM=valeur`). */
export const ENV_ARG = "--e2e-env";

/** Nom de l'enveloppe de l'application, dans le dossier de la session (écrite par `wdio.conf.ts`). */
export const WRAPPER = "media-analyzer.sh";

/** Arguments de l'enveloppe qui posent `env` pour l'application, en tête de ses arguments. */
export function envArgs(env: Record<string, string>): string[] {
  return Object.entries(env).flatMap(([k, v]) => {
    if (!/^[A-Z_][A-Z0-9_]*$/.test(k)) throw new Error(`nom de variable refusé : ${k}`);
    return [ENV_ARG, `${k}=${v}`];
  });
}

/**
 * Langue du système : `LANG` = `lang`, plus les variables de `extra` (`LC_MESSAGES`, `LANGUAGE`…) ;
 * celles qui l'emporteraient sur `LANG` (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LC_CTYPE`),
 * héritées de l'environnement du lanceur, sont vidées (vide = absente pour la glibc et GLib).
 * Aucune locale n'est compilée : une locale absente de la machine reste absente, comme chez un
 * utilisateur qui ne l'a pas générée.
 */
export function langEnv(lang: string, extra: Record<string, string> = {}): Record<string, string> {
  return { LANGUAGE: "", LC_ALL: "", LC_MESSAGES: "", LC_CTYPE: "", LANG: lang, ...extra };
}

/**
 * PID de l'application de la session : processus dont l'exécutable est `$MA_E2E_REAL_BIN` et dont
 * l'environnement porte le dossier de travail de la session (lecture de `/proc`).
 */
function appPids(): number[] {
  const marker = `MA_WORK_DIR=${session().workDir}`;
  return readdirSync("/proc")
    .filter((d) => /^\d+$/.test(d))
    .filter((d) => {
      try {
        const bin = readFileSync(`/proc/${d}/environ`, "utf8").split("\0");
        const real = bin.find((v) => v.startsWith("MA_E2E_REAL_BIN="))?.slice("MA_E2E_REAL_BIN=".length);
        return real !== undefined && bin.includes(marker) && readFileSync(`/proc/${d}/cmdline`, "utf8").split("\0")[0] === real;
      } catch {
        return false; // Processus parti entre-temps, ou d'un autre utilisateur.
      }
    })
    .map(Number);
}

/** Envoie `signal` à chaque processus de `pids` (déjà parti : sans effet). */
function signal(pids: number[], sig: NodeJS.Signals): void {
  for (const pid of pids) {
    try {
      process.kill(pid, sig);
    } catch {
      // Déjà parti.
    }
  }
}

/**
 * Arrête l'application de la session (SIGTERM, puis SIGKILL après 10 s) et attend sa fin. La fin
 * de la session WebDriver tue l'enveloppe sans que l'arrêt soit relayé : l'application lui survit.
 */
async function stopApp(): Promise<void> {
  const pids = appPids();
  if (pids.length === 0) throw new Error(`application de la session introuvable (MA_WORK_DIR=${session().workDir}) : rien à arrêter avant la relance`);
  signal(pids, "SIGTERM");
  const deadline = Date.now() + 20_000;
  let killed = false;
  while (appPids().length > 0) {
    if (!killed && Date.now() > deadline - 10_000) {
      signal(appPids(), "SIGKILL");
      killed = true;
    }
    if (Date.now() > deadline) throw new Error(`application de la session toujours en vie après SIGKILL : ${appPids().join(", ")}`);
    await new Promise((r) => setTimeout(r, 100));
  }
}

/**
 * Relance l'application dans une nouvelle session WebDriver (même `tauri-driver`, même dossier de
 * session, mêmes réglages et même fichier passé à la commande), avec les variables `env` posées
 * par l'enveloppe à la place de celles d'avant.
 */
export async function relaunch(env: Record<string, string>): Promise<void> {
  const caps = browser.requestedCapabilities as WebdriverIO.Capabilities & { "tauri:options": { application: string; args: string[] } };
  const { application, args } = caps["tauri:options"];
  let rest = args;
  while (rest[0] === ENV_ARG) rest = rest.slice(2);
  // La fin de la session WebDriver laisse l'application ouverte ; une 2e instance passerait ses
  // arguments à celle-ci (instance unique) au lieu de démarrer : elle est arrêtée avant la relance.
  try {
    await browser.deleteSession();
  } catch {
    // Session déjà fermée : l'application est arrêtée quand même.
  }
  await stopApp();
  await browser.reloadSession({ ...caps, "tauri:options": { application, args: [...envArgs(env), ...rest] } } as WebdriverIO.Capabilities);
}

export function session(): E2eEnv {
  const raw = process.env[E2E_ENV];
  if (raw === undefined) throw new Error(`${E2E_ENV} absent : lancer par npm run e2e:tauri`);
  return JSON.parse(raw) as E2eEnv;
}

/** Lignes terminées du journal `MA_TEST_LOG` lues jusqu'ici (`parseTestLog`). */
export function testLog(): Record<string, unknown>[] {
  const { log } = session();
  if (!existsSync(log)) return [];
  return parseTestLog(readFileSync(log, "utf8"));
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

/** Valeur du message `id` du catalogue de l'interface `lang` (une ligne `id = valeur` de `locales/<lang>/ui.ftl`). */
export function catalogue(lang: "fr" | "en", id: string): string {
  const line = readFileSync(new URL(`../../../locales/${lang}/ui.ftl`, import.meta.url), "utf8")
    .split("\n")
    .find((l) => l.startsWith(`${id} =`));
  if (line === undefined) throw new Error(`${id} absent de locales/${lang}/ui.ftl`);
  return line.slice(id.length + 2).trim();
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

/** Numéro incrusté de l'image dessinée, lu sur les pixels du canvas de la vue Vidéo (`views.ts`). */
export function shownCode(): Promise<number | null> {
  return browser.execute(frameCode, VIDEO_CANVAS, false);
}

/** Canvas effacé en noir puis lu, dans le même script (garde de l'oracle, `frameCode`). */
export function clearedCode(): Promise<number | null> {
  return browser.execute(frameCode, VIDEO_CANVAS, true);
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

/**
 * Attend que l'image `pres` soit annoncée par la vue et que ses pixels portent son numéro (décalé de
 * `codeOffset` : `code_offsets` du manifeste, MPTS).
 */
export async function waitFrame(pres: number, timeout = 30_000, codeOffset = 0): Promise<void> {
  let last: [number | null, number | null] = [null, null];
  try {
    await browser.waitUntil(
      async () => {
        last = [await shownPres(), await shownCode()];
        return last[0] === pres && last[1] === codeOf(pres + codeOffset);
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

/**
 * Ouvre `path` par notre fenêtre d'ouverture (Ctrl+O, chemin saisi, Entrée), la seule de
 * l'application, dans la fenêtre aussi (revue finale de M8b) ; puis attend le fichier ouvert.
 */
export async function openByDialog(path: string): Promise<void> {
  await browser.execute(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  });
  await browser.keys(["Control", "o"]);
  const field = $('[data-testid="open-path"]');
  await field.waitForDisplayed({ timeout: 10_000 });
  await field.setValue(path);
  await until("chemin saisi", async () => (await field.getValue()) === path);
  await $('[data-testid="open-dlg-action"]').click();
  await waitOpened(path);
}

/**
 * Saut par « Aller à » (clic dans le champ, texte remplacé au clavier, Entrée), puis image `pres`
 * vérifiée sur les pixels (numéro décalé de `codeOffset`, voir `waitFrame`).
 */
export async function goTo(pres: number, codeOffset = 0): Promise<void> {
  await $('[data-testid="goto-input"]').click();
  await browser.keys(["Control", "a"]);
  // Une touche par action : WebKitWebDriver perd la 2e de deux touches identiques dans une même suite (« 88 » → « 8 »).
  for (const key of [...String(pres), "Enter"]) await browser.keys(key);
  await waitFrame(pres, 30_000, codeOffset);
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
