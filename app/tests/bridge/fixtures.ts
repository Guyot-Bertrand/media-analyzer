// Banc Playwright sur le pont : un processus `ma-bridge` par fichier de test (lancé en `beforeAll`,
// tué en `afterAll` par `bridgePerFile`), avec dossier de configuration (`XDG_CONFIG_HOME`) et
// dossier de travail (`MA_WORK_DIR`) temporaires : aucun réglage ne fuit d'un fichier à l'autre.
// Le pont sert `dist/` (`npm run build`), ou `dist-mock/` pour la pseudo-langue (option `build`) ;
// binaire : `$MA_BRIDGE_BIN`. Corpus généré : `$MA_CORPUS_DIR` (défaut `corpus/generated` du
// dépôt) ; corpus public (flux de conformité, IMG.GRID.01 seulement) : `$MA_CORPUS_PUBLIC` (défaut
// `corpus/public` du dépôt). Dossiers ignorés par git.
import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { test as base, expect, type Page } from "@playwright/test";

/** Pont lancé pour le fichier de test en cours. */
export interface BridgeInfo {
  /** URL imprimée par le pont (`http://127.0.0.1:<port>/media-analyzer/?token=…`), ouverte telle quelle. */
  url: string;
  configDir: string;
  workDir: string;
}

export interface AppPage {
  page: Page;
  /** Saisie du chemin du fichier du corpus (dialogue d'ouverture), puis attente de l'état prêt. */
  openFile(name: string): Promise<void>;
  /** Saisie d'un chemin absolu, puis attente de l'état prêt. */
  openPath(path: string): Promise<void>;
}

/** Constructions servables : `dist/` (celle de `cargo xtask ui serve`) ou `dist-mock/`. */
const BUILDS = {
  dist: fileURLToPath(new URL("../../dist", import.meta.url)),
  "dist-mock": fileURLToPath(new URL("../../dist-mock", import.meta.url)),
} as const;

/** Chemin d'un fichier du corpus généré ; absent ⇒ échec explicite. */
export function corpusFile(name: string): string {
  const dir = process.env["MA_CORPUS_DIR"] || fileURLToPath(new URL("../../../corpus/generated", import.meta.url));
  const path = join(dir, name);
  if (!existsSync(path)) {
    throw new Error(`corpus absent : lancer cargo xtask corpus gen (${path})`);
  }
  return path;
}

/**
 * Chemin du flux de conformité `file` (nom du flux de `corpus/public.toml` et son extension) du
 * corpus public, lu comme `ma-testkit::public_file` ; absent ⇒ échec explicite avec la commande qui
 * le télécharge.
 */
export function publicCorpusFile(stream: string, ext: "264" | "265"): string {
  const dir = process.env["MA_CORPUS_PUBLIC"] || fileURLToPath(new URL("../../../corpus/public", import.meta.url));
  const path = join(dir, `${stream}.${ext}`);
  if (!existsSync(path)) {
    throw new Error(`corpus public absent : cargo xtask corpus fetch --only ${stream} (${path})`);
  }
  return path;
}

interface Running {
  info: BridgeInfo;
  root: string;
  child: ChildProcess;
}

let running: Running | null = null;

/** Attente bornée de la ligne `URL:` du pont (garde, pas un minutage de test). */
const URL_TIMEOUT_MS = 30_000;
/** Attente bornée de l'arrêt propre après SIGTERM, avant SIGKILL. */
const STOP_TIMEOUT_MS = 10_000;

/** Options du pont d'un fichier de test. */
export interface BridgeOptions {
  /**
   * Contenu de `settings.toml` posé dans le dossier de configuration avant le lancement (le moteur
   * lit ses réglages au démarrage), par exemple `analysis.launch = "always"`.
   */
  settings?: string;
  /**
   * Taille (octets) d'un fichier dont la première indexation est retenue à mi-parcours, images
   * publiées, jusqu'à son annulation (`MA_TEST_HOLD_INDEX`, pont construit avec la feature
   * `test-hooks` par `cargo xtask ci` / `cargo xtask ui check`) : une indexation visiblement en
   * cours, sans dépendre du minutage.
   */
  holdIndexOfSize?: number;
  /**
   * Fichier dont la création lève la retenue de `holdIndexOfSize` (`MA_TEST_HOLD_RELEASE`) :
   * l'indexation reprend jusqu'au bout.
   */
  holdReleaseFile?: string;
  /**
   * Construction servie par le pont : `dist` (défaut) ou `dist-mock`, la même application avec la
   * pseudo-langue (`?pseudo=1`, honorée seulement en développement et dans la construction `mock`) ;
   * sans `?mock=` dans l'URL, `dist-mock` parle au pont comme `dist`.
   */
  build?: keyof typeof BUILDS;
  /** Dossier d'une autre construction, à la place de `build` (profil du rendu, `profile.spec.ts`). */
  staticDir?: string;
}

/** Lance `$MA_BRIDGE_BIN --port 0 --static <construction>` et lit sa ligne `URL:`. */
async function launch(o: BridgeOptions): Promise<Running> {
  const bin = process.env["MA_BRIDGE_BIN"];
  if (bin === undefined || bin === "") {
    throw new Error("MA_BRIDGE_BIN non défini (cargo build -p ma-bridge, puis son chemin)");
  }
  const build = o.build ?? "dist";
  const dist = o.staticDir ?? BUILDS[build];
  if (!existsSync(join(dist, "index.html"))) {
    if (o.staticDir !== undefined) throw new Error(`${dist}/index.html absent (construction donnée par staticDir)`);
    throw new Error(`${dist}/index.html absent : lancer ${build === "dist" ? "npm run build" : "npm run build:mock"}`);
  }
  const root = mkdtempSync(join(tmpdir(), "ma-bridge-e2e-"));
  const configDir = join(root, "config");
  const workDir = join(root, "work");
  let child: ChildProcess | null = null;
  try {
    mkdirSync(configDir);
    mkdirSync(workDir);
    if (o.settings !== undefined) {
      mkdirSync(join(configDir, "media-analyzer"));
      writeFileSync(join(configDir, "media-analyzer", "settings.toml"), o.settings);
    }
    const hold = {
      ...(o.holdIndexOfSize === undefined ? {} : { MA_TEST_HOLD_INDEX: String(o.holdIndexOfSize) }),
      ...(o.holdReleaseFile === undefined ? {} : { MA_TEST_HOLD_RELEASE: o.holdReleaseFile }),
    };
    const proc = spawn(bin, ["--port", "0", "--static", dist], {
      env: { ...process.env, XDG_CONFIG_HOME: configDir, MA_WORK_DIR: workDir, ...hold },
      stdio: ["ignore", "pipe", "inherit"],
    });
    child = proc;
    const url = await new Promise<string>((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error(`ma-bridge n'a pas imprimé son URL en ${URL_TIMEOUT_MS / 1000} s`));
      }, URL_TIMEOUT_MS);
      const lines = createInterface({ input: proc.stdout });
      let held = false;
      lines.on("line", (line) => {
        if (line.startsWith("URL: ")) {
          clearTimeout(timer);
          if (o.holdIndexOfSize !== undefined && !held) {
            reject(
              new Error(
                `retenue d'indexation non armée (MA_TEST_HOLD_INDEX=${o.holdIndexOfSize}, aucune ligne « HOLD: ${o.holdIndexOfSize} ») : pont construit sans la feature ma-bridge/test-hooks (cargo xtask ui check le construit dans target/e2e)`,
              ),
            );
          } else {
            resolve(line.slice("URL: ".length).trim());
          }
        } else if (line === `HOLD: ${o.holdIndexOfSize}`) {
          held = true;
        } else {
          console.log(`[ma-bridge] ${line}`);
        }
      });
      proc.once("error", (e) => {
        clearTimeout(timer);
        reject(e);
      });
      proc.once("exit", (code, signal) => {
        clearTimeout(timer);
        reject(new Error(`ma-bridge arrêté avant son URL (code ${code}, signal ${signal})`));
      });
    });
    return { info: { url, configDir, workDir }, root, child: proc };
  } catch (e) {
    // Lancement raté : pont arrêté (s'il vit encore) et dossier temporaire retiré.
    await stop({ root, child });
    throw e;
  }
}

/** Arrête le pont (SIGTERM, puis SIGKILL après une attente bornée) et retire ses dossiers. */
async function stop(r: { root: string; child: ChildProcess | null }): Promise<void> {
  const child = r.child;
  if (child !== null && child.exitCode === null && child.signalCode === null) {
    const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
    child.kill("SIGTERM");
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<"late">((resolve) => {
      timer = setTimeout(() => resolve("late"), STOP_TIMEOUT_MS);
    });
    if ((await Promise.race([exited, late])) === "late") {
      console.error(`ma-bridge sourd à SIGTERM après ${STOP_TIMEOUT_MS / 1000} s : SIGKILL`);
      child.kill("SIGKILL");
      await exited;
    }
    clearTimeout(timer);
  }
  rmSync(r.root, { recursive: true, force: true });
}

/**
 * À appeler en tête de chaque fichier de `tests/bridge/` : un pont pour le fichier, lancé avant
 * son premier test et tué après le dernier (réglages du moteur : `o.settings`).
 */
export function bridgePerFile(o: BridgeOptions = {}): void {
  test.beforeAll(async () => {
    running = await launch(o);
  });
  test.afterAll(async () => {
    const r = running;
    running = null;
    if (r !== null) await stop(r);
  });
}

/**
 * Réponses du moteur reçues par la page (WebSocket du pont), relues par les tests comme
 * référence de ce que l'interface affiche : réponses prêtes (`{ type: "ready", value }`) et
 * résultats des tâches différées (`job_result`, variante nommée comme la méthode).
 */
export interface EngineReplies {
  /** Valeurs rendues pour `method`, dans l'ordre d'arrivée, avec leur requête. */
  of(method: string): { request: unknown; value: unknown }[];
}

/** Écoute le WebSocket de la page ; à poser avant son ouverture (`page.goto`). */
function listenReplies(page: Page): EngineReplies {
  const sent = new Map<number, { method: string; request: unknown }>();
  /** Requête d'origine des tâches différées, par numéro de tâche. */
  const jobs = new Map<number, { method: string; request: unknown }>();
  const got: { method: string; request: unknown; value: unknown }[] = [];
  page.on("websocket", (ws) => {
    ws.on("framesent", (f) => {
      const m = JSON.parse(String(f.payload)) as { id?: number; method?: string; request?: unknown };
      if (m.id !== undefined && m.method !== undefined) sent.set(m.id, { method: m.method, request: m.request });
    });
    ws.on("framereceived", (f) => {
      const m = JSON.parse(String(f.payload)) as { id?: number; ok?: { type?: string; value?: unknown; job?: number } | number };
      if (m.id === undefined || m.ok === undefined || m.ok === null) return;
      const call = sent.get(m.id);
      if (call === undefined) return;
      // `open` rend le numéro de la session ouverte, `settings` et `set_settings` les réglages (ni
      // `Reply` ni `Answer`).
      if (call.method === "open" || call.method === "settings" || call.method === "set_settings") {
        got.push({ ...call, value: m.ok });
        return;
      }
      if (typeof m.ok === "number") return;
      const ok = m.ok;
      if (call.method === "job_result") {
        const job = (call.request as { job: number }).job;
        const origin = jobs.get(job);
        if (origin !== undefined && ok.type === origin.method) got.push({ ...origin, value: ok.value });
      } else if (ok.type === "ready") {
        got.push({ ...call, value: ok.value });
      } else if (ok.type === "deferred" && ok.job !== undefined) {
        jobs.set(ok.job, call);
      }
    });
  });
  return { of: (method) => got.filter((g) => g.method === method).map(({ request, value }) => ({ request, value })) };
}

/**
 * Lancement à la demande (`analysis.launch = "on_demand"`) ou décodage logiciel : attend le bandeau
 * de proposition des analyses, qui arrive au-dessus de la vue à la fin de l'indexation. Sa place est
 * réservée (la vue ne bouge pas, `analysis_banner_does_not_shift_launch_button`) ; l'attendre avant
 * de cliquer dans la vue garde chaque test à l'état d'après l'indexation, celui qu'il vérifie
 * (analyses proposées, aucune lancée), quel que soit le temps de l'indexation.
 */
export async function analysisProposed(page: Page): Promise<void> {
  await expect(page.getByTestId("analysis-banner")).toBeVisible({ timeout: 60_000 });
}

/** Analyses finies, après les avoir vues lancées (au plus 30 s). */
export async function analysesDone(page: Page): Promise<void> {
  const view = page.getByTestId("report-view");
  await expect(view)
    .toHaveAttribute("data-running", "true", { timeout: 30_000 })
    .catch(() => undefined);
  await expect(view).toHaveAttribute("data-running", "false", { timeout: 900_000 });
}

/** Affiche le dialogue d'ouverture par le bouton « Ouvrir… » de la barre d'outils (toute langue). */
export async function showOpenDialog(page: Page): Promise<void> {
  await page.getByTestId("toolbar-open").click();
  await expect(page.getByTestId("open-path")).toBeFocused();
}

export const test = base.extend<{ bridge: BridgeInfo; app: AppPage; engine: EngineReplies }>({
  engine: async ({ page }, provide) => {
    await provide(listenReplies(page));
  },
  // eslint-disable-next-line no-empty-pattern -- forme imposée par Playwright (aucune dépendance)
  bridge: async ({}, provide) => {
    if (running === null) {
      throw new Error("pont absent : appeler bridgePerFile() en tête du fichier de test");
    }
    await provide(running.info);
  },
  // `engine` écoute avant l'ouverture de la page.
  app: async ({ page, bridge, engine }, provide) => {
    await page.goto(bridge.url);
    await expect(page.getByTestId("connection")).toHaveAttribute("data-state", "up");
    const openPath = async (path: string): Promise<void> => {
      // Dialogue d'ouverture (bouton « Ouvrir… » de la barre d'outils, sur l'accueil comme sur
      // l'écran principal), saisie du chemin, Entrée. Une page neuve peut reprendre la session
      // ouverte par le test précédent (même pont) : on attend la session dont `open` a rendu le
      // numéro, puis son état prêt.
      const marker = page.getByTestId("session");
      const opened = engine.of("open").length;
      await showOpenDialog(page);
      await page.getByTestId("open-path").fill(path);
      await page.getByTestId("open-path").press("Enter");
      await expect.poll(() => engine.of("open").length).toBeGreaterThan(opened);
      const id = engine.of("open")[opened]?.value;
      await expect(marker).toHaveAttribute("data-session", String(id));
      await expect(marker).toHaveAttribute("data-state", "ready");
    };
    await provide({
      page,
      openPath,
      openFile: (name: string) => openPath(corpusFile(name)),
    });
  },
});

export { expect };
