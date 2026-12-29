// Tests bout en bout de la fenêtre Tauri (WebdriverIO 9, `tauri-driver`, `WebKitWebDriver`), sous
// Xvfb (`npm run e2e:tauri` lance `xvfb-run -a`). Un fichier de test = une session = une instance de
// l'application, lancée par `tauri:options.application` avec ses arguments (`--static app/dist`,
// fichier de la commande) et un environnement propre : `MA_WORK_DIR`, dossiers XDG (réglages),
// journal `MA_TEST_LOG`, dialogue injecté `MA_TEST_DIALOG` (voir `SETUPS`). Les variables passent
// par `tauri-driver`, lancé par session avec elles ; WebKitWebDriver et l'application en héritent.
// Variables de l'application seule (langue du système, par exemple) : un test les pose en
// relançant l'application (`relaunch` de `harness.ts`, nouvelle session WebDriver sur le même
// `tauri-driver`) ; l'enveloppe les reçoit en tête de ses arguments (`envArgs`).
//
// Binaire : `$MA_E2E_BIN` (défaut `target/e2e/debug/media-analyzer`, construit avec
// `--features test-hooks,ma-ffmpeg/<ffmpegN>` par `cargo xtask ci`, jamais livré). Interface :
// `$MA_E2E_STATIC` (défaut `app/dist`, `npm run build`) ; pour la pseudo-langue (`pseudo.e2e.ts`)
// seulement, `$MA_E2E_STATIC_MOCK` (défaut `dist-mock` à côté, `npm run build:mock`). Corpus
// généré : `$MA_CORPUS_DIR` (défaut `corpus/generated`). Un bus D-Bus de session privé (instance unique isolée de l'application de
// l'utilisateur) est lancé pour toute l'exécution. Résultats : `target/ui/tauri-e2e.json` (rapports
// JSON des sessions fusionnés), lus par `cargo xtask trace` au niveau `e2e`.
import { type ChildProcess, spawn } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect, createServer } from "node:net";
import { homedir, tmpdir } from "node:os";
import { basename, delimiter, join } from "node:path";
import { fileURLToPath } from "node:url";
import { SevereServiceError } from "webdriverio";
import { E2E_ENV, ENV_ARG, type E2eEnv, WRAPPER } from "./harness";

const APP = fileURLToPath(new URL("../..", import.meta.url));
const REPO = join(APP, "..");
const BIN = process.env["MA_E2E_BIN"] || join(REPO, "target/e2e/debug/media-analyzer");
const STATIC = process.env["MA_E2E_STATIC"] || join(APP, "dist");
/** Construction `mock` (pseudo-langue honorée par `?pseudo=1`), à côté de l'interface. */
const STATIC_MOCK = process.env["MA_E2E_STATIC_MOCK"] || join(STATIC, "..", "dist-mock");
const CORPUS = process.env["MA_CORPUS_DIR"] || join(REPO, "corpus/generated");
/**
 * Banc de mesure (`measure.e2e.ts`, Tâche 13 de M6b) : seulement avec `MA_MEASURE=1`, et alors
 * seul ; ses rapports vont à côté de ses mesures, jamais dans `target/ui` (lu par la traçabilité).
 */
const MEASURE = process.env["MA_MEASURE"] === "1";
const MEASURE_OUT = process.env["MA_MEASURE_OUT"] || join(REPO, "target/bench/m7/ui");
const RESULTS_DIR = MEASURE ? join(MEASURE_OUT, "wdio") : join(REPO, "target/ui/tauri-e2e");
const RESULTS = MEASURE ? join(MEASURE_OUT, "wdio.json") : join(REPO, "target/ui/tauri-e2e.json");
/** Mesure sur l'écran réel (`npm run measure:screen`) : l'affichage Wayland de l'utilisateur est gardé. */
const REAL_SCREEN = MEASURE && process.env["MA_MEASURE_SCREEN"] === "real";

// Arrêt par signal (Ctrl+C, SIGTERM de `cargo xtask measure` à tout le groupe) : sans
// gestionnaire, Node sortirait sans ses écouteurs `exit`, et `tauri-driver` (lancé `detached`,
// avec l'application), comme le bus D-Bus, survivraient. Lu par le lanceur et chaque processus de
// travail : la sortie explicite les arrête (`cleanupSessionSync`, `stopBusSync`).
for (const [signal, code] of [
  ["SIGINT", 130],
  ["SIGTERM", 143],
  ["SIGHUP", 129],
] as const) {
  process.once(signal, () => process.exit(code));
}

/** Préparation d'une session, par fichier de test. */
interface Setup {
  /** Fichier passé à la commande : nom du corpus généré, ou copie sous un chemin à espaces et accents. */
  file?: string | { copyOf: string; as: string };
  /** Contenu de `settings.toml` (réglages lus au démarrage du moteur). */
  settings?: string;
  /**
   * Fichier ouvert par notre fenêtre d'ouverture (`openByDialog`), nom du corpus généré ; aussi
   * posé dans `MA_TEST_DIALOG` pour la commande native `open_dialog` (que l'interface n'appelle plus).
   */
  dialog?: string;
  /** Interface servie : `dist` (défaut) ou `dist-mock` (même application, pseudo-langue en plus). */
  build?: "dist" | "dist-mock";
}

/** Analyses lancées dès la fin de l'indexation, sans sourdine (rapport complet de `tr_flood`). */
const ANALYSE_ALL = 'version = 1\n[analysis]\nlaunch = "always"\n[report]\nmute_after = 0\n';

const SETUPS: Record<string, Setup> = {
  "open.e2e.ts": { file: { copyOf: "ts_cbr25.ts", as: "« dossier é »/l'essai 1.ts" }, dialog: "h264_720p_closed.ts" },
  "video.e2e.ts": { file: "ts_cbr25.ts" },
  "video-hevc.e2e.ts": { file: "hevc_720p_main10.ts" },
  "drop.e2e.ts": {},
  "recent.e2e.ts": {},
  "report.e2e.ts": { file: "tr_flood.ts", settings: ANALYSE_ALL },
  "quit.e2e.ts": { file: "ts_cbr25.ts" },
  "csp.e2e.ts": {},
  "sweeps.e2e.ts": { settings: ANALYSE_ALL },
  "pseudo.e2e.ts": { settings: ANALYSE_ALL, build: "dist-mock" },
  "measure.e2e.ts": { settings: ANALYSE_ALL },
  "sync.e2e.ts": { file: "tr_cc.ts", settings: ANALYSE_ALL },
  "layout.e2e.ts": { file: "ts_ref.ts" },
  "image.e2e.ts": { file: "bars_8bit.ts" },
  // Corpus HLS servi par `test-http-server`, ouvert par son URL dans le test.
  "hls.e2e.ts": {},
  // MPD DASH servis par `test-http-server`, ouverts par leur URL dans le test.
  "dash.e2e.ts": {},
  // MP4 local (commande), par URL et CMAF servis par `test-http-server` ; fragment seul par la fenêtre d'ouverture.
  "mp4.e2e.ts": { file: "mp4_h264_aac.mp4", dialog: "frag_lone.m4s" },
  // Conformité lancée d'office ; deux séquences de tailles différentes par la fenêtre d'ouverture.
  "sheet.e2e.ts": { file: "h264_level_rate.ts", dialog: "h264_two_sequences.h264", settings: ANALYSE_ALL },
  "workspace.e2e.ts": { file: "ts_cbr25.ts" },
  // Réglages par défaut : la passe des buffers attend l'ouverture de l'onglet Timing.
  "timing.e2e.ts": { file: "ts_cbr25.ts" },
};

/** Fichiers lancés : le banc de mesure seul avec `MA_MEASURE=1`, sinon tous les autres. */
const SPECS = Object.keys(SETUPS).filter((s) => (s === "measure.e2e.ts") === MEASURE);

/** Chemin d'un fichier du corpus généré ; absent ⇒ échec explicite. */
function corpusFile(name: string): string {
  const path = join(CORPUS, name);
  if (!existsSync(path)) throw new Error(`corpus absent : lancer cargo xtask corpus gen (${path})`);
  return path;
}

/** Programme cherché dans `PATH`, puis dans `extra`. */
function which(program: string, extra: string[] = []): string | null {
  const dirs = [...(process.env["PATH"] ?? "").split(delimiter), ...extra];
  return dirs.map((d) => join(d, program)).find((p) => p !== program && existsSync(p)) ?? null;
}

/** Port libre de 127.0.0.1 (lié puis relâché). */
function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = createServer();
    srv.once("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      srv.close(() => (typeof addr === "object" && addr !== null ? resolve(addr.port) : reject(new Error("port"))));
    });
  });
}

// Ports choisis une fois par le lanceur, repris par les processus de travail (qui héritent de son
// environnement) : jamais le 4444 fixe d'une autre instance de la machine.
process.env["MA_E2E_PORT"] ||= String(await freePort());
process.env["MA_E2E_NATIVE_PORT"] ||= String(await freePort());
const PORT = Number(process.env["MA_E2E_PORT"]);
const NATIVE_PORT = Number(process.env["MA_E2E_NATIVE_PORT"]);

/** Tue un groupe de processus (lancé `detached`) ; groupe déjà vide : sans effet. */
function killGroup(pid: number | undefined, signal: NodeJS.Signals): void {
  if (pid === undefined) return;
  try {
    process.kill(-pid, signal);
  } catch {
    // Groupe déjà parti.
  }
}

/** Vrai tant qu'un processus du groupe `pid` existe. */
function groupAlive(pid: number): boolean {
  try {
    process.kill(-pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** SIGTERM au groupe, puis SIGKILL s'il survit à `graceMs`. */
async function stopGroup(pid: number | undefined, graceMs = 5_000): Promise<void> {
  if (pid === undefined) return;
  killGroup(pid, "SIGTERM");
  const deadline = Date.now() + graceMs;
  while (groupAlive(pid) && Date.now() < deadline) await new Promise((r) => setTimeout(r, 50));
  killGroup(pid, "SIGKILL");
}

/** Bus D-Bus de session privé (sans activation de services), lancé par `onPrepare`. */
let bus: { child: ChildProcess; dir: string } | null = null;

async function startBus(): Promise<string> {
  const dir = mkdtempSync(join(tmpdir(), "ma-tauri-bus-"));
  const conf = join(dir, "bus.conf");
  writeFileSync(
    conf,
    '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" ' +
      '"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">\n' +
      `<busconfig><type>session</type><listen>unix:dir=${dir}</listen><auth>EXTERNAL</auth>` +
      '<policy context="default"><allow send_destination="*" eavesdrop="true"/>' +
      '<allow eavesdrop="true"/><allow own="*"/></policy></busconfig>\n',
  );
  const child = spawn("dbus-daemon", [`--config-file=${conf}`, "--nofork", "--print-address=1"], {
    stdio: ["ignore", "pipe", "inherit"],
    detached: true,
  });
  bus = { child, dir };
  // Lanceur qui sort sans `onComplete` (erreur, Ctrl+C) : bus arrêté quand même.
  process.once("exit", stopBusSync);
  const address = await new Promise<string>((resolve, reject) => {
    let out = "";
    child.once("error", reject);
    child.once("exit", (code) => reject(new Error(`dbus-daemon sorti (${code})`)));
    child.stdout?.on("data", (d: Buffer) => {
      out += d.toString();
      const line = out.split("\n")[0];
      if (out.includes("\n") && line !== undefined) resolve(line.trim());
    });
  });
  if (!address.startsWith("unix:")) throw new Error(`adresse du bus : ${address}`);
  return address;
}

/** Arrêt immédiat du bus (synchrone, aussi à la sortie du lanceur). */
function stopBusSync(): void {
  if (bus === null) return;
  killGroup(bus.child.pid, "SIGKILL");
  rmSync(bus.dir, { recursive: true, force: true });
  bus = null;
}

/** Adresse du bus privé, posée par `onPrepare` ; jamais celle du bus de l'utilisateur. */
const BUS_ENV = "MA_E2E_BUS";

/** Session en cours (processus de travail) : `tauri-driver` et dossier temporaire. */
let driver: ChildProcess | null = null;
let sessionRoot: string | null = null;

/**
 * Nettoyage synchrone de la session : groupe de `tauri-driver` (WebKitWebDriver, enveloppe,
 * application) tué, dossier retiré. Appelé à la sortie du processus de travail, ce qui couvre un
 * `afterSession` jamais appelé (session non créée).
 */
function cleanupSessionSync(): void {
  killGroup(driver?.pid, "SIGKILL");
  driver = null;
  if (sessionRoot !== null) rmSync(sessionRoot, { recursive: true, force: true });
  sessionRoot = null;
}

/** Vrai si quelque chose écoute sur `port` de 127.0.0.1. */
function listening(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const s = connect(port, "127.0.0.1", () => {
      s.destroy();
      resolve(true);
    });
    s.once("error", () => resolve(false));
  });
}

/** Prépare la session de `spec` : dossiers, réglages, fichier, enveloppe ; rend l'environnement. */
function prepare(spec: string): { env: E2eEnv; args: string[]; wrapper: string } {
  const setup = SETUPS[spec];
  if (setup === undefined) throw new Error(`${spec} : aucune préparation dans SETUPS (wdio.conf.ts)`);
  const ui = setup.build === "dist-mock" ? STATIC_MOCK : STATIC;
  if (!existsSync(join(ui, "index.html"))) throw new Error(`${ui}/index.html absent : lancer npm run build (ou build:mock)`);
  if (!existsSync(BIN)) {
    throw new Error(`${BIN} absent : cargo build -p ma-app --features test-hooks,ma-ffmpeg/<ffmpegN> --target-dir target/e2e`);
  }
  const root = mkdtempSync(join(tmpdir(), "ma-tauri-e2e-"));
  sessionRoot = root;
  const dirs = { config: join(root, "config"), work: join(root, "work"), runtime: join(root, "runtime") };
  for (const d of Object.values(dirs)) mkdirSync(d, { recursive: true, mode: 0o700 });
  // Téléchargements du test : l'application les lit à son lancement, jamais le vrai dossier.
  writeFileSync(join(dirs.config, "user-dirs.dirs"), `XDG_DOWNLOAD_DIR="${join(root, "downloads")}"\n`);
  if (setup.settings !== undefined) {
    mkdirSync(join(dirs.config, "media-analyzer"));
    writeFileSync(join(dirs.config, "media-analyzer", "settings.toml"), setup.settings);
  }
  let file: string | null = null;
  if (typeof setup.file === "string") {
    file = corpusFile(setup.file);
  } else if (setup.file !== undefined) {
    file = join(root, setup.file.as);
    mkdirSync(join(file, ".."), { recursive: true });
    copyFileSync(corpusFile(setup.file.copyOf), file);
  }
  const env: E2eEnv = {
    root,
    workDir: dirs.work,
    log: join(root, "journal.jsonl"),
    exitFile: join(root, "exit-code"),
    file,
    dialog: setup.dialog === undefined ? null : corpusFile(setup.dialog),
    corpus: CORPUS,
    bin: BIN,
    ui,
  };
  // Enveloppe : pose les variables passées en tête des arguments (`--e2e-env NOM=valeur`, voir
  // `envArgs` de `harness.ts`), relaie les signaux au binaire et écrit son code de sortie (« Quitter
  // l'application » ⇒ 0), que WebKitWebDriver, son parent, ne rend pas.
  const wrapper = join(root, WRAPPER);
  writeFileSync(
    wrapper,
    `#!/bin/sh\nwhile [ "$1" = "${ENV_ARG}" ]; do export "$2"; shift 2; done\n` +
      `"$MA_E2E_REAL_BIN" "$@" &\nchild=$!\ntrap 'kill -TERM "$child" 2>/dev/null' TERM INT HUP\n` +
      `while :; do wait "$child"; code=$?; kill -0 "$child" 2>/dev/null || break; done\n` +
      `echo "$code" > "$MA_E2E_EXIT_FILE"\nexit "$code"\n`,
  );
  chmodSync(wrapper, 0o700);
  return { env, args: ["--static", ui, ...(file === null ? [] : [file])], wrapper };
}

/**
 * Attend que le `tauri-driver` qu'on vient de lancer écoute sur son port (garde bornée, pas un
 * minutage de test) ; le port était libre avant son lancement (`beforeSession`) : ce qui y répond
 * ensuite est lui, tant qu'il n'est pas sorti.
 */
async function driverReady(child: ChildProcess): Promise<void> {
  const deadline = Date.now() + 20_000;
  for (;;) {
    if (child.exitCode !== null || child.signalCode !== null) {
      throw new Error(`tauri-driver sorti (${child.exitCode ?? child.signalCode})`);
    }
    if (await listening(PORT)) return;
    if (Date.now() > deadline) throw new Error(`tauri-driver n'écoute pas sur ${PORT}`);
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** Application impossible à lancer : la création de la session échoue, et le fichier de test avec. */
const FAILED_APP = "/nonexistent/ma-e2e-session-non-preparee";

/** Fusionne les rapports JSON des sessions en un seul fichier pour la traçabilité. */
function mergeResults(): void {
  if (!existsSync(RESULTS_DIR)) return;
  const runs = readdirSync(RESULTS_DIR)
    .filter((f) => f.endsWith(".json"))
    .sort()
    .map((f) => JSON.parse(readFileSync(join(RESULTS_DIR, f), "utf8")) as { suites?: unknown[]; state?: Record<string, number> });
  const state = { passed: 0, failed: 0, skipped: 0 };
  for (const r of runs) for (const k of Object.keys(state) as (keyof typeof state)[]) state[k] += r.state?.[k] ?? 0;
  writeFileSync(RESULTS, JSON.stringify({ framework: "webdriverio", suites: runs.flatMap((r) => r.suites ?? []), state }, null, 2));
}

const tauriDriver = process.env["TAURI_DRIVER"] || which("tauri-driver", [join(homedir(), ".cargo/bin")]);
const nativeDriver = which("WebKitWebDriver");

export const config: WebdriverIO.Config = {
  runner: "local",
  tsConfigPath: fileURLToPath(new URL("./tsconfig.json", import.meta.url)),
  specs: SPECS.map((s) => `./${s}`),
  maxInstances: 1,
  hostname: "127.0.0.1",
  port: PORT,
  // Application fixée par `beforeSession` ; sans elle, la session échoue.
  capabilities: [{ maxInstances: 1, "tauri:options": { application: FAILED_APP, args: [] } } as WebdriverIO.Capabilities],
  logLevel: "warn",
  bail: 0,
  reporters: [
    "spec",
    ["json", { outputDir: RESULTS_DIR, outputFileFormat: (o: { cid: string }) => `results-${o.cid}.json` }],
  ],
  framework: "mocha",
  // Banc de mesure : séries longues (repos de 10 min compris), délai par test relevé.
  mochaOpts: {
    ui: "bdd",
    timeout: MEASURE ? 7_200_000 : 180_000,
    // Banc de mesure : une partie seulement (`MA_MEASURE_GREP`, titre des tests).
    ...(MEASURE && process.env["MA_MEASURE_GREP"] ? { grep: process.env["MA_MEASURE_GREP"] } : {}),
  },
  waitforTimeout: 30_000,
  connectionRetryCount: 0,
  // Banc de mesure : une série entière tient dans un seul `execute` (plusieurs minutes).
  ...(MEASURE ? { connectionRetryTimeout: 3_600_000 } : {}),

  // Les erreurs des crochets ne sont que journalisées par WebdriverIO, sauf `SevereServiceError`
  // (arrêt de l'exécution) : chaque vérification de `onPrepare` en lève une.
  onPrepare: async () => {
    const missing = [
      ["xvfb-run (DISPLAY)", process.env["DISPLAY"] || REAL_SCREEN ? "ok" : null],
      ["tauri-driver (cargo install tauri-driver --locked)", tauriDriver],
      ["WebKitWebDriver (paquet webkit2gtk-driver)", nativeDriver],
      ["dbus-daemon (paquet dbus)", which("dbus-daemon")],
    ].filter(([, v]) => v === null || v === undefined);
    if (missing.length > 0) {
      throw new SevereServiceError(`bout en bout Tauri : absent(s) : ${missing.map(([n]) => n).join(", ")} (BUILD.md)`);
    }
    rmSync(RESULTS_DIR, { recursive: true, force: true });
    rmSync(RESULTS, { force: true });
    mkdirSync(RESULTS_DIR, { recursive: true });
    // Jamais le bus de l'utilisateur : sans bus privé, aucune session (`beforeSession`).
    delete process.env["DBUS_SESSION_BUS_ADDRESS"];
    delete process.env[BUS_ENV];
    let address: string;
    try {
      address = await startBus();
    } catch (e) {
      stopBusSync();
      throw new SevereServiceError(`bout en bout Tauri : bus D-Bus privé non démarré : ${String(e)}`);
    }
    process.env["DBUS_SESSION_BUS_ADDRESS"] = address;
    process.env[BUS_ENV] = address;
  },

  onComplete: async () => {
    mergeResults();
    if (bus !== null) {
      await stopGroup(bus.child.pid);
      stopBusSync();
    }
  },

  // Échec de la préparation : `afterSession` ne serait pas appelé (pas de session) et l'erreur
  // ne serait que journalisée ; tout est nettoyé ici et la session est rendue impossible, ce qui
  // fait échouer le fichier de test.
  beforeSession: async (_config, capabilities, specs) => {
    const caps = capabilities as { "tauri:options": { application: string; args: string[] } };
    const spec = basename(fileURLToPath(specs[0] ?? "file:///inconnu"));
    try {
      const bus = process.env[BUS_ENV];
      if (bus === undefined || bus === "") throw new Error(`${BUS_ENV} absent : bus D-Bus privé non démarré`);
      if (await listening(PORT)) throw new Error(`port ${PORT} déjà occupé (tauri-driver d'une session précédente ?)`);
      const { env, args, wrapper } = prepare(spec);
      process.once("exit", cleanupSessionSync);
      Object.assign(process.env, { [E2E_ENV]: JSON.stringify(env) });
      const childEnv: NodeJS.ProcessEnv = {
        ...process.env,
        DBUS_SESSION_BUS_ADDRESS: bus,
        GDK_BACKEND: "x11",
        NO_AT_BRIDGE: "1",
        XDG_CONFIG_HOME: join(env.root, "config"),
        XDG_DATA_HOME: join(env.root, "data"),
        XDG_CACHE_HOME: join(env.root, "cache"),
        XDG_RUNTIME_DIR: join(env.root, "runtime"),
        MA_WORK_DIR: env.workDir,
        MA_NO_NOTIFY: "1",
        MA_TEST_LOG: env.log,
        MA_E2E_REAL_BIN: BIN,
        MA_E2E_EXIT_FILE: env.exitFile,
      };
      if (!REAL_SCREEN) delete childEnv["WAYLAND_DISPLAY"];
      delete childEnv["MA_TEST_DIALOG"];
      if (env.dialog !== null) childEnv["MA_TEST_DIALOG"] = env.dialog;
      driver = spawn(
        tauriDriver ?? "tauri-driver",
        ["--port", String(PORT), "--native-port", String(NATIVE_PORT), "--native-driver", nativeDriver ?? "WebKitWebDriver"],
        { env: childEnv, stdio: ["ignore", "inherit", "inherit"], detached: true },
      );
      await driverReady(driver);
      caps["tauri:options"] = { application: wrapper, args };
    } catch (e) {
      cleanupSessionSync();
      caps["tauri:options"] = { application: FAILED_APP, args: [] };
      console.error(`bout en bout Tauri : session de ${spec} non préparée : ${String(e)}`);
    }
  },

  afterSession: async () => {
    // tauri-driver, WebKitWebDriver, l'enveloppe et l'application : un seul groupe, arrêté
    // proprement, puis le nettoyage synchrone (qui n'a plus rien à faire à la sortie).
    await stopGroup(driver?.pid);
    cleanupSessionSync();
    process.removeListener("exit", cleanupSessionSync);
  },
};
