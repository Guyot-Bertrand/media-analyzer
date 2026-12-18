// Page de comparaison aux maquettes (`npm run visual:compare`, M7 Tâche 9) : maquette et
// application côte à côte pour l'écran principal, en français et en anglais, thèmes sombre et
// clair, à 1920 × 1080, dans `target/visual/index.html` (page locale, rien n'est publié).
//
// - Application : construction `dist/` (faite par le script npm) servie par le pont
//   (`$MA_BRIDGE_BIN`, défaut : celui de `cargo xtask ci`, `target/e2e/debug/ma-bridge`), un pont
//   par état, réglages du moteur et dossiers temporaires ; fichier `ts_ref.ts` du corpus généré
//   (`$MA_CORPUS_DIR`, défaut `corpus/generated`) ouvert depuis l'accueil (`tests/mock/visual.ts`).
// - Maquette : planche « Écran principal » de l'export `docs/design/maquettes-mvp.html`, langue et
//   thème posés par les valeurs par défaut de ses propriétés (`lang`, `theme` de `Main.dc.html`).
//   Les polices Google de la maquette sont servies depuis `@fontsource` (copies locales).
//
// Captures par le Chromium sans tête de Playwright, jamais dans une fenêtre. Aucune requête ne
// sort de la machine : toute adresse externe est refusée.
import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";
import { chromium } from "@playwright/test";
import {
  openVisual,
  VISUAL_FILE,
  VISUAL_STATES,
  VISUAL_VIEWPORT,
  visualName,
  visualSettings,
} from "../tests/mock/visual.ts";

const APP = join(dirname(fileURLToPath(import.meta.url)), "..");
const ROOT = join(APP, "..");
const OUT = join(ROOT, "target", "visual");
const EXPORT = join(ROOT, "docs", "design", "maquettes-mvp.html");
/** Titre de la planche de l'écran principal dans l'export (`canvas.json`). */
const MAIN_BOARD = "Écran principal — onglet Vidéo";
const DIST = join(APP, "dist");
const BRIDGE = process.env.MA_BRIDGE_BIN || join(ROOT, "target", "e2e", "debug", "ma-bridge");
const CORPUS = process.env.MA_CORPUS_DIR || join(ROOT, "corpus", "generated");
/**
 * Dossier fixe d'où le fichier est ouvert (copie) : la barre de titre montre son chemin, le même à
 * chaque comparaison et sans le chemin du dépôt (ni nom d'utilisateur).
 */
const SHOWN_DIR = join(tmpdir(), "media-analyzer-visual");
/** Durée maximale de toute la comparaison. */
const DEADLINE_MS = 10 * 60_000;
/** Attente bornée de la ligne `URL:` du pont. */
const URL_TIMEOUT_MS = 30_000;

/** Ponts en vie, arrêtés à l'abandon. */
const bridges = new Set();
/** Requêtes hors de la machine refusées (toutes pages) : une seule fait échouer la comparaison. */
const refused = [];

/** Adresse fictive des polices locales servies à la maquette. */
const FONT_HOST = "https://fonts.gstatic.com/__local/";

const deadline = setTimeout(() => {
  console.error(`comparaison non finie en ${DEADLINE_MS / 1000} s : abandon`);
  for (const b of bridges) {
    b.child.kill("SIGKILL");
    rmSync(b.root, { recursive: true, force: true });
  }
  rmSync(SHOWN_DIR, { recursive: true, force: true });
  process.exit(2);
}, DEADLINE_MS);
deadline.unref();

/** Feuille `@font-face` des polices de la maquette (Plex Sans 400/500/600, Mono 400/500). */
function localFontCss() {
  const sheets = [
    ["ibm-plex-sans", ["400", "500", "600"]],
    ["ibm-plex-mono", ["400", "500"]],
  ];
  return sheets
    .flatMap(([pkg, weights]) =>
      weights.map((w) =>
        readFileSync(join(APP, "node_modules", "@fontsource", pkg, `${w}.css`), "utf8").replaceAll(
          "url(./files/",
          `url(${FONT_HOST}${pkg}/`,
        ),
      ),
    )
    .join("\n");
}

/**
 * Refuse toute requête hors de la machine (notée dans `refused`) ; sert les polices de la maquette
 * depuis `@fontsource`. À poser sur chaque contexte avant sa première page.
 */
async function offline(context) {
  const css = localFontCss();
  await context.route(/^https?:\/\/(?!127\.0\.0\.1[:/])/, async (route) => {
    const url = route.request().url();
    if (url.startsWith("https://fonts.googleapis.com/css2")) {
      await route.fulfill({ contentType: "text/css", body: css });
    } else if (url.startsWith(FONT_HOST)) {
      const [pkg, file] = url.slice(FONT_HOST.length).split("/");
      const path = join(APP, "node_modules", "@fontsource", pkg, "files", file);
      await route.fulfill({ contentType: file.endsWith(".woff2") ? "font/woff2" : "font/woff", body: readFileSync(path) });
    } else {
      refused.push(url);
      await route.abort();
    }
  });
}

/**
 * Source autonome de la planche « Écran principal » de l'export, tirée par le navigateur (l'export
 * déballe chaque planche en document `blob:`).
 */
async function mainBoardSource(browser) {
  const context = await browser.newContext();
  await offline(context);
  const page = await context.newPage();
  await page.goto(pathToFileURL(EXPORT).href);
  const frame = page.locator(`section.board iframe[title="${MAIN_BOARD}"]`);
  await frame.waitFor({ state: "attached", timeout: 60_000 });
  const src = await frame.evaluate(async (f) => (await fetch(f.src)).text());
  await context.close();
  return src;
}

/**
 * Planche à la langue et au thème de `s` : valeurs par défaut des propriétés `lang` et `theme` de
 * `Main` (seule déclaration de propriétés de la planche ; les composants les reçoivent de `Main`).
 */
function boardFor(src, s) {
  const q = "&quot;";
  const set = (text, prop, from, to) => {
    const old = `${q}${prop}${q}:{${q}editor${q}:${q}enum${q},${q}options${q}:`;
    const at = text.indexOf(old);
    if (at < 0 || text.indexOf(old, at + 1) >= 0) throw new Error(`propriété « ${prop} » de Main non reconnue`);
    const def = `${q}default${q}:${q}${from}${q}`;
    const end = text.indexOf(def, at);
    if (end < 0 || end - at > 200) throw new Error(`défaut de « ${prop} » non reconnu`);
    return text.slice(0, end) + `${q}default${q}:${q}${to}${q}` + text.slice(end + def.length);
  };
  return set(set(src, "lang", "fr", s.lang), "theme", "dark", s.theme);
}

/** Capture de la maquette à l'état `s`. */
async function captureMockup(context, src, s, file) {
  const html = join(OUT, "src", `maquette-${visualName(s)}.html`);
  writeFileSync(html, boardFor(src, s));
  const page = await context.newPage();
  await page.goto(pathToFileURL(html).href);
  // Planche rendue : barre d'état de la maquette présente, polices chargées.
  await page.getByText(s.lang === "fr" ? "Index en cache" : "Index cached").first().waitFor({ timeout: 60_000 });
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  await page.screenshot({ path: file, animations: "disabled", caret: "hide" });
  await page.close();
}

/**
 * Lance le pont sur `dist/` avec les réglages de l'état `s` (dossiers de configuration et de
 * travail temporaires) et lit sa ligne `URL:`.
 */
async function startBridge(s) {
  const root = mkdtempSync(join(tmpdir(), "ma-visual-"));
  const configDir = join(root, "config");
  const workDir = join(root, "work");
  mkdirSync(join(configDir, "media-analyzer"), { recursive: true });
  mkdirSync(workDir);
  writeFileSync(join(configDir, "media-analyzer", "settings.toml"), visualSettings(s));
  const child = spawn(BRIDGE, ["--port", "0", "--static", DIST], {
    env: { ...process.env, XDG_CONFIG_HOME: configDir, MA_WORK_DIR: workDir },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const bridge = { child, root };
  bridges.add(bridge);
  try {
    const url = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`pont sans URL en ${URL_TIMEOUT_MS / 1000} s`)), URL_TIMEOUT_MS);
      createInterface({ input: child.stdout }).on("line", (line) => {
        if (line.startsWith("URL: ")) {
          clearTimeout(timer);
          resolve(line.slice("URL: ".length).trim());
        }
      });
      child.once("error", (e) => {
        clearTimeout(timer);
        reject(e);
      });
      child.once("exit", (code) => {
        clearTimeout(timer);
        reject(new Error(`pont arrêté avant son URL (code ${code})`));
      });
    });
    return { ...bridge, url };
  } catch (e) {
    await stopBridge(bridge);
    throw e;
  }
}

/** Arrête le pont (SIGTERM, SIGKILL après 10 s) et retire ses dossiers. */
async function stopBridge(bridge) {
  const { child } = bridge;
  if (child.exitCode === null && child.signalCode === null) {
    const exited = new Promise((resolve) => child.once("exit", resolve));
    child.kill("SIGTERM");
    const late = setTimeout(() => child.kill("SIGKILL"), 10_000);
    await exited;
    clearTimeout(late);
  }
  bridges.delete(bridge);
  rmSync(bridge.root, { recursive: true, force: true });
}

/** Capture de l'application à l'état `s`, sur un pont à ses réglages. */
async function captureApp(context, s, file) {
  const bridge = await startBridge(s);
  try {
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    await openVisual(page, bridge.url, join(SHOWN_DIR, VISUAL_FILE), s);
    await page.screenshot({ path: file, animations: "disabled", caret: "hide" });
    await page.close();
    if (errors.length > 0) console.warn(`application ${visualName(s)} : ${errors.join(" ; ")}`);
  } finally {
    await stopBridge(bridge);
  }
}

const LABELS = {
  fr: "français",
  en: "anglais",
  dark: "sombre",
  light: "clair",
};

/** Page de comparaison. */
function indexHtml() {
  const sections = VISUAL_STATES.map((s) => {
    const n = visualName(s);
    return `
<section id="${n}">
  <h2>${LABELS[s.lang]}, thème ${LABELS[s.theme]}</h2>
  <div class="pair" data-mode="side">
    <figure><figcaption>Maquette</figcaption><a href="maquette-${n}.png"><img src="maquette-${n}.png" alt="Maquette, ${n}"></a></figure>
    <figure><figcaption>Application</figcaption><a href="app-${n}.png"><img src="app-${n}.png" alt="Application, ${n}"></a></figure>
    <div class="overlay"><img src="maquette-${n}.png" alt=""><img class="top" src="app-${n}.png" alt=""></div>
  </div>
</section>`;
  }).join("\n");
  return `<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8">
<title>Media Analyzer — application et maquettes</title>
<style>
  body { margin: 0; padding: 16px 24px; font: 14px/1.4 system-ui, sans-serif; background: #1a1d22; color: #e6e6e6; }
  h1 { font-size: 18px; margin: 0 0 4px; }
  h2 { font-size: 15px; margin: 24px 0 8px; }
  nav, .controls { display: flex; gap: 16px; align-items: center; flex-wrap: wrap; margin: 8px 0; }
  a { color: #a99bff; }
  .pair[data-mode="side"] { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .pair[data-mode="side"] .overlay { display: none; }
  .pair[data-mode="overlay"] figure { display: none; }
  figure { margin: 0; }
  figcaption { font-size: 12px; color: #a0a0a0; margin-bottom: 4px; }
  img { display: block; width: 100%; height: auto; border: 1px solid #333; }
  .overlay { position: relative; max-width: 1920px; }
  .overlay img.top { position: absolute; inset: 0; opacity: var(--mix, 0.5); }
</style>
</head>
<body>
<h1>Écran principal : maquette et application</h1>
<p>1920 × 1080, Chromium sans tête. Maquette : export <code>docs/design/maquettes-mvp.html</code>.
Application : moteur réel par le pont, fichier <code>ts_ref.ts</code> du corpus généré (celui des enregistrements du mock).
Cliquer une capture l'ouvre en taille réelle.</p>
<nav>${VISUAL_STATES.map((s) => `<a href="#${visualName(s)}">${LABELS[s.lang]}, ${LABELS[s.theme]}</a>`).join("")}</nav>
<div class="controls">
  <label><input type="radio" name="mode" value="side" checked> côte à côte</label>
  <label><input type="radio" name="mode" value="overlay"> superposées</label>
  <label>application <input id="mix" type="range" min="0" max="100" value="50"> maquette</label>
</div>
${sections}
<script>
  for (const r of document.querySelectorAll('input[name="mode"]')) {
    r.addEventListener("change", () => {
      for (const p of document.querySelectorAll(".pair")) p.dataset.mode = r.value;
    });
  }
  document.getElementById("mix").addEventListener("input", (e) => {
    document.documentElement.style.setProperty("--mix", String(1 - e.target.value / 100));
  });
</script>
</body>
</html>
`;
}

async function main() {
  for (const [what, path, hint] of [
    ["pont", BRIDGE, "cargo build -p ma-bridge, puis MA_BRIDGE_BIN"],
    ["construction", join(DIST, "index.html"), "npm run build"],
    ["corpus", join(CORPUS, VISUAL_FILE), "cargo xtask corpus gen"],
  ]) {
    if (!existsSync(path)) throw new Error(`${what} absent : ${path} (${hint})`);
  }
  mkdirSync(join(OUT, "src"), { recursive: true });
  // Page d'une comparaison précédente retirée : un échec ne laisse pas une page périmée.
  rmSync(join(OUT, "index.html"), { force: true });
  mkdirSync(SHOWN_DIR, { recursive: true });
  copyFileSync(join(CORPUS, VISUAL_FILE), join(SHOWN_DIR, VISUAL_FILE));
  const browser = await chromium.launch({ headless: true });
  try {
    const src = await mainBoardSource(browser);
    for (const s of VISUAL_STATES) {
      const context = await browser.newContext({
        viewport: VISUAL_VIEWPORT,
        deviceScaleFactor: 1,
        locale: s.lang === "fr" ? "fr-FR" : "en-US",
        colorScheme: s.theme,
        reducedMotion: "reduce",
      });
      await offline(context);
      context.setDefaultTimeout(30_000);
      const n = visualName(s);
      await captureMockup(context, src, s, join(OUT, `maquette-${n}.png`));
      await captureApp(context, s, join(OUT, `app-${n}.png`));
      await context.close();
      console.log(`${n} : capturé`);
    }
    if (refused.length > 0) {
      throw new Error(`requêtes hors de la machine refusées (${refused.length}) : ${[...new Set(refused)].join(", ")}`);
    }
    writeFileSync(join(OUT, "index.html"), indexHtml());
    console.log(`page : ${join(OUT, "index.html")}`);
  } finally {
    await browser.close();
    rmSync(SHOWN_DIR, { recursive: true, force: true });
  }
}

await main();
