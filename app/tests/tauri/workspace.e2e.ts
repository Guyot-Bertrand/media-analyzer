// Espace de travail dans la fenêtre (SET.WORK.01) : la base d'un fichier (`ma-<pid>-<nonce>-<n>.sqlite`
// et ses `-wal`/`-shm`, dossier `MA_WORK_DIR` de la session) n'existe que pendant que ce fichier est
// ouvert. Ouvrir un autre fichier supprime la base du précédent ; après un `kill -9`, le démarrage
// suivant supprime la base laissée, et garde celle d'une autre instance vivante. « Quitter
// proprement » : `quit.e2e.ts`.
//
// Instances en plus de celle de la session, lancées par ce test seulement, sous le même Xvfb, sans
// bus D-Bus (adresse sans serveur : l'instance unique est sautée, l'application démarre seule) et
// avec le même dossier de travail. Seuls leurs PID, connus du test et retrouvés par `instancePids`,
// reçoivent un signal ; jamais un nom de processus.
import { type ChildProcess, spawn } from "node:child_process";
import { closeSync, existsSync, openSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, instancePids, invoke, session, until, waitFrame, waitOpened } from "./harness";

/** Fichiers de l'instance `pid` dans le dossier de travail (verrou et bases). */
function filesOf(pid: string | number): string[] {
  return readdirSync(session().workDir)
    .filter((n) => n.startsWith(`ma-${pid}-`))
    .sort();
}

/** Bases (`.sqlite` et compagnons) de l'instance `pid`. */
function basesOf(pid: string | number): string[] {
  return filesOf(pid).filter((n) => /\.sqlite(-wal|-shm)?$/.test(n));
}

/** Instances lancées par ce test, arrêtées à la fin quoi qu'il arrive. */
const launched: ChildProcess[] = [];

/**
 * Lance une instance de l'application dans le dossier de travail de la session, sous l'affichage
 * Xvfb du banc, `file` passé à la commande (aucun fichier si `null`).
 */
function launch(file: string | null): ChildProcess {
  const s = session();
  const display = process.env["DISPLAY"];
  if (display === undefined || display === "") throw new Error("DISPLAY absent : lancer par npm run e2e:tauri (Xvfb)");
  const env: NodeJS.ProcessEnv = { ...process.env };
  // Jamais l'écran réel ni le bus de l'utilisateur (ni celui, privé, de la session).
  delete env["WAYLAND_DISPLAY"];
  delete env["MA_TEST_DIALOG"];
  const n = launched.length;
  Object.assign(env, {
    DISPLAY: display,
    GDK_BACKEND: "x11",
    NO_AT_BRIDGE: "1",
    DBUS_SESSION_BUS_ADDRESS: `unix:path=${join(s.root, `no-bus-${n}`)}`,
    XDG_CONFIG_HOME: join(s.root, "config"),
    XDG_DATA_HOME: join(s.root, `data-${n}`),
    XDG_CACHE_HOME: join(s.root, `cache-${n}`),
    XDG_RUNTIME_DIR: join(s.root, "runtime"),
    MA_WORK_DIR: s.workDir,
    MA_NO_NOTIFY: "1",
    MA_TEST_LOG: join(s.root, `journal-${n}.jsonl`),
  });
  // Sorties de l'instance dans le dossier de la session, citées si elle ne s'arrête pas.
  const out = openSync(outputOf(n), "w");
  const child = spawn(s.bin, ["--static", s.ui, ...(file === null ? [] : [file])], { env, stdio: ["ignore", out, out] });
  closeSync(out);
  if (child.pid === undefined) throw new Error(`${s.bin} non lancé`);
  launched.push(child);
  return child;
}

/** Fichier des sorties de la `n`-ième instance lancée. */
function outputOf(n: number): string {
  return join(session().root, `instance-${n}.log`);
}

/** Attend la fin de `child` (au plus `ms`) ; l'échec cite la fin de ses sorties. */
async function exited(child: ChildProcess, ms = 20_000): Promise<void> {
  try {
    await until(`fin du processus ${child.pid}`, () => Promise.resolve(child.exitCode !== null || child.signalCode !== null), ms);
  } catch (e) {
    const log = outputOf(launched.indexOf(child));
    const tail = existsSync(log) ? readFileSync(log, "utf8").slice(-2_000) : "(aucune sortie)";
    throw new Error(`${e instanceof Error ? e.message : String(e)} ; sorties : ${tail}`, { cause: e });
  }
}

/** Signal à une instance lancée par ce test, seulement si son PID est celui d'une instance du dossier. */
function signalOwn(child: ChildProcess, sig: NodeJS.Signals): void {
  const pid = String(child.pid);
  if (!launched.includes(child) || !instancePids().includes(pid)) {
    throw new Error(`PID ${pid} : pas une instance lancée par le banc dans le dossier de travail (${instancePids().join(", ")})`);
  }
  child.kill(sig);
}

describe("workspace", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("workspace.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await waitFrame(0);
  });

  after(async () => {
    for (const child of launched) {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill("SIGKILL");
        await exited(child).catch(() => undefined);
      }
    }
  });

  it("opening another file removes the base of the previous file", async () => {
    covers("SET.WORK.01");
    const pids = instancePids();
    expect(pids).toHaveLength(1);
    const [app] = pids;
    if (app === undefined) throw new Error("instance de la session introuvable");
    const before = basesOf(app);
    expect(before.filter((n) => n.endsWith(".sqlite")).length).toBeGreaterThan(0);
    const other = join(session().corpus, "h264_720p_closed.ts");
    await invoke("test_drop", { paths: [other] });
    await waitOpened(other);
    await waitFrame(0);
    await until(`base du fichier précédent supprimée (${before.join(", ")})`, () =>
      Promise.resolve(before.every((n) => !existsSync(join(session().workDir, n)))),
    );
    // Le fichier ouvert a sa base, d'un autre nom ; aucune autre instance.
    const now = basesOf(app).filter((n) => n.endsWith(".sqlite"));
    expect(now.length).toBeGreaterThan(0);
    expect(now.filter((n) => before.includes(n))).toEqual([]);
    expect(instancePids()).toEqual([app]);
  });

  it("after kill -9 the next start removes the stale base and keeps the base of a live instance", async () => {
    covers("SET.WORK.01");
    const [app] = instancePids();
    if (app === undefined) throw new Error("instance de la session introuvable");
    // Verrou et bases de l'instance de la session (les `-wal`/`-shm` vont et viennent avec SQLite).
    const live = filesOf(app).filter((n) => n.endsWith(".lock") || n.endsWith(".sqlite"));
    expect(live.some((n) => n.endsWith(".lock"))).toBe(true);
    expect(live.some((n) => n.endsWith(".sqlite"))).toBe(true);

    // Instance tuée : un fichier ouvert, donc une base ; puis `kill -9` par son PID.
    const killed = launch(join(session().corpus, "ts_cbr25.ts"));
    const killedPid = String(killed.pid);
    await until(
      `base de l'instance ${killedPid}`,
      () => Promise.resolve(basesOf(killedPid).some((n) => n.endsWith(".sqlite"))),
      60_000,
    );
    signalOwn(killed, "SIGKILL");
    await exited(killed);
    expect(killed.signalCode).toBe("SIGKILL");
    const stale = filesOf(killedPid);
    expect(stale.some((n) => n.endsWith(".lock"))).toBe(true);
    expect(stale.some((n) => n.endsWith(".sqlite"))).toBe(true);
    // Rien ne nettoie sans démarrage : la base laissée reste.
    await new Promise((r) => setTimeout(r, 1_000));
    expect(filesOf(killedPid)).toEqual(stale);

    // Démarrage suivant (sans fichier) : la base laissée part, celle de l'instance vivante reste.
    const next = launch(null);
    const nextPid = String(next.pid);
    await until(`verrou de l'instance ${nextPid}`, () => Promise.resolve(filesOf(nextPid).some((n) => n.endsWith(".lock"))), 60_000);
    await until(`fichiers de l'instance tuée supprimés (${stale.join(", ")})`, () => Promise.resolve(filesOf(killedPid).length === 0), 30_000);
    for (const n of live) expect(existsSync(join(session().workDir, n))).toBe(true);
    expect(instancePids().sort()).toEqual([app, nextPid].sort());

    // L'instance démarrée s'arrête proprement : ses fichiers partent avec elle.
    signalOwn(next, "SIGTERM");
    await exited(next);
    expect(filesOf(nextPid)).toEqual([]);
    expect(instancePids()).toEqual([app]);
  });
});
