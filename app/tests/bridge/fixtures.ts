// Banc Playwright sur le pont : un processus `ma-bridge` par fichier de test (lancé en `beforeAll`,
// tué en `afterAll` par `bridgePerFile`), avec dossier de configuration (`XDG_CONFIG_HOME`) et
// dossier de travail (`MA_WORK_DIR`) temporaires : aucun réglage ne fuit d'un fichier à l'autre.
// Le pont sert `dist/` (`npm run build`) ; binaire : `$MA_BRIDGE_BIN`. Corpus généré :
// `$MA_CORPUS_DIR` (défaut `~/media-analyzer-corpus/generated`).
import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdtempSync, mkdirSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { test as base, expect, type Page } from "@playwright/test";

/** Pont lancé pour le fichier de test en cours. */
export interface BridgeInfo {
  /** URL imprimée par le pont (`http://127.0.0.1:<port>/?token=…`). */
  url: string;
  configDir: string;
  workDir: string;
}

export interface AppPage {
  page: Page;
  /** Saisie du chemin du fichier du corpus, puis attente de l'état prêt. */
  openFile(name: string): Promise<void>;
}

const DIST = fileURLToPath(new URL("../../dist", import.meta.url));

/** Chemin d'un fichier du corpus généré ; absent ⇒ échec explicite. */
export function corpusFile(name: string): string {
  const dir = process.env["MA_CORPUS_DIR"] ?? join(homedir(), "media-analyzer-corpus/generated");
  const path = join(dir, name);
  if (!existsSync(path)) {
    throw new Error(`corpus absent : lancer cargo xtask corpus gen (${path})`);
  }
  return path;
}

interface Running {
  info: BridgeInfo;
  root: string;
  child: ChildProcess;
}

let running: Running | null = null;

/** Lance `$MA_BRIDGE_BIN --port 0 --static dist` et lit sa ligne `URL:`. */
async function launch(): Promise<Running> {
  const bin = process.env["MA_BRIDGE_BIN"];
  if (bin === undefined || bin === "") {
    throw new Error("MA_BRIDGE_BIN non défini (cargo build -p ma-bridge, puis son chemin)");
  }
  if (!existsSync(join(DIST, "index.html"))) {
    throw new Error(`${DIST}/index.html absent : lancer npm run build`);
  }
  const root = mkdtempSync(join(tmpdir(), "ma-bridge-e2e-"));
  const configDir = join(root, "config");
  const workDir = join(root, "work");
  mkdirSync(configDir);
  mkdirSync(workDir);
  const child = spawn(bin, ["--port", "0", "--static", DIST], {
    env: { ...process.env, XDG_CONFIG_HOME: configDir, MA_WORK_DIR: workDir },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const url = await new Promise<string>((resolve, reject) => {
    const lines = createInterface({ input: child.stdout });
    lines.on("line", (line) => {
      if (line.startsWith("URL: ")) {
        resolve(line.slice("URL: ".length).trim());
      } else {
        console.log(`[ma-bridge] ${line}`);
      }
    });
    child.once("error", reject);
    child.once("exit", (code, signal) => {
      reject(new Error(`ma-bridge arrêté avant son URL (code ${code}, signal ${signal})`));
    });
  });
  return { info: { url, configDir, workDir }, root, child };
}

/** Arrête le pont (SIGTERM, arrêt propre) et retire ses dossiers. */
async function stop(r: Running): Promise<void> {
  if (r.child.exitCode === null && r.child.signalCode === null) {
    const exited = new Promise((resolve) => r.child.once("exit", resolve));
    r.child.kill("SIGTERM");
    await exited;
  }
  rmSync(r.root, { recursive: true, force: true });
}

/**
 * À appeler en tête de chaque fichier de `tests/bridge/` : un pont pour le fichier, lancé avant
 * son premier test et tué après le dernier.
 */
export function bridgePerFile(): void {
  test.beforeAll(async () => {
    running = await launch();
  });
  test.afterAll(async () => {
    const r = running;
    running = null;
    if (r !== null) await stop(r);
  });
}

export const test = base.extend<{ bridge: BridgeInfo; app: AppPage }>({
  // eslint-disable-next-line no-empty-pattern -- forme imposée par Playwright (aucune dépendance)
  bridge: async ({}, provide) => {
    if (running === null) {
      throw new Error("pont absent : appeler bridgePerFile() en tête du fichier de test");
    }
    await provide(running.info);
  },
  app: async ({ page, bridge }, provide) => {
    await page.goto(bridge.url);
    await expect(page.getByTestId("connection")).toHaveAttribute("data-state", "up");
    await provide({
      page,
      async openFile(name: string): Promise<void> {
        // Champ de saisie du chemin et état de session : posés par l'écran d'ouverture.
        await page.getByTestId("open-path").fill(corpusFile(name));
        await page.getByTestId("open-path").press("Enter");
        await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
      },
    });
  },
});

export { expect };
