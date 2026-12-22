// Serveur HTTP local des parcours OTT (`test-http-server` de `ma-testkit`, feature `http`) : sert un
// dossier du corpus généré sur 127.0.0.1, port libre. Binaire : `$MA_TEST_HTTP_SERVER` (posé par
// `cargo xtask ui check` et la CI), sinon `target/e2e/debug/test-http-server`
// (`cargo build -p ma-testkit --features http --bin test-http-server --target-dir target/e2e`).
// Le serveur écrit `PORT <n>` puis sert jusqu'à la fermeture de son entrée standard : `stop` la
// ferme, puis tue le processus s'il traîne. Aucune requête ne sort de la machine.
import { type ChildProcess, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

/** Attente bornée de la ligne `PORT` (garde, pas un minutage de test). */
const PORT_TIMEOUT_MS = 20_000;
/** Attente bornée de l'arrêt après la fermeture de l'entrée standard, avant SIGKILL. */
const STOP_TIMEOUT_MS = 5_000;

/** Serveur lancé : son origine et son arrêt. */
export interface TestHttpServer {
  /** `http://127.0.0.1:<port>`. */
  origin: string;
  /** URL d'un chemin relatif au dossier servi. */
  url(path: string): string;
  /** Ferme l'entrée standard du serveur et attend sa sortie (SIGKILL après une attente bornée). */
  stop(): Promise<void>;
}

/** Binaire du serveur ; absent ⇒ échec explicite avec la commande qui le construit. */
export function testHttpServerBin(): string {
  const bin =
    process.env["MA_TEST_HTTP_SERVER"] || fileURLToPath(new URL("../../../target/e2e/debug/test-http-server", import.meta.url));
  if (!existsSync(bin)) {
    throw new Error(
      `test-http-server absent (${bin}) : cargo build -p ma-testkit --features http --bin test-http-server --target-dir target/e2e`,
    );
  }
  return bin;
}

/** Lance le serveur sur `root` (fautes : `--fault <chemin>=<faute>`, voir `ma_testkit::http::parse_fault`). */
export async function startTestHttpServer(root: string, faults: string[] = []): Promise<TestHttpServer> {
  const args = ["--root", root, ...faults.flatMap((f) => ["--fault", f])];
  const child: ChildProcess = spawn(testHttpServerBin(), args, { stdio: ["pipe", "pipe", "inherit"] });
  const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
  const stop = async (): Promise<void> => {
    if (child.exitCode !== null || child.signalCode !== null) return;
    child.stdin?.end();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<"late">((resolve) => {
      timer = setTimeout(() => resolve("late"), STOP_TIMEOUT_MS);
    });
    if ((await Promise.race([exited, late])) === "late") {
      child.kill("SIGKILL");
      await exited;
    }
    clearTimeout(timer);
  };
  try {
    const port = await new Promise<number>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`test-http-server : pas de ligne PORT en ${PORT_TIMEOUT_MS / 1000} s`)), PORT_TIMEOUT_MS);
      const stdout = child.stdout;
      if (stdout === null) {
        clearTimeout(timer);
        reject(new Error("test-http-server : sortie standard absente"));
        return;
      }
      createInterface({ input: stdout }).on("line", (line) => {
        const m = /^PORT (\d+)$/.exec(line);
        if (m !== null) {
          clearTimeout(timer);
          resolve(Number(m[1]));
        }
      });
      child.once("error", (e) => {
        clearTimeout(timer);
        reject(e);
      });
      child.once("exit", (code, signal) => {
        clearTimeout(timer);
        reject(new Error(`test-http-server arrêté avant son port (code ${code}, signal ${signal})`));
      });
    });
    const origin = `http://127.0.0.1:${port}`;
    return { origin, url: (path) => `${origin}/${path.replace(/^\/+/, "")}`, stop };
  } catch (e) {
    await stop();
    throw e;
  }
}
