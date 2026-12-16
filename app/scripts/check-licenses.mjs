// Licences des paquets npm de l'interface (`npm run licenses`). Les paquets installés sont listés
// par npm lui-même (`npm ls --all --parseable`, avec `--omit=dev` pour l'arbre de production) et la
// licence de chacun est lue dans son `package.json` (champ `license`, ou l'ancien `licenses`) : aucun
// outil tiers (l'ancien vérificateur tirait 14 vulnérabilités npm, revue finale M6a C-I3).
//
// Liste admise (Global Constraints de M6a) : MIT, ISC, Apache-2.0, BSD-2-Clause, BSD-3-Clause, 0BSD,
// CC0-1.0, BlueOak-1.0.0, MPL-2.0, Python-2.0, Unlicense ; OFL-1.1 pour les seules polices
// (`@fontsource/*`).
//
// Outils de développement seulement (paquets hors de l'arbre de production, jamais livrés) :
// CC-BY-4.0 et MIT-0 admis en plus (décision du porteur pour M6a : données et outillage de
// construction courants, par exemple `caniuse-lite` et `@csstools/*`). M6b (WebdriverIO 9, tests
// bout en bout de la fenêtre) : Zlib (`pako`, via `jszip`) et CC-BY-3.0 (`spdx-exceptions`, données)
// admis de même ; `css-value@0.0.1` ne déclare pas sa licence dans son `package.json`, son `Readme.md`
// porte la licence MIT (relevée à la main, version exacte seulement).
//
// Les expressions SPDX sont évaluées ici (`OR` : l'une admise suffit ; `AND` : toutes admises ;
// une liste de licences : toutes admises). Un paquet sans licence déclarée est refusé.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ALLOWED = [
  "MIT",
  "ISC",
  "Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "0BSD",
  "CC0-1.0",
  "BlueOak-1.0.0",
  "MPL-2.0",
  "Python-2.0",
  "Unlicense",
];
const FONT_LICENSE = "OFL-1.1";
const FONT_PREFIX = "@fontsource/";
const DEV_ONLY = ["CC-BY-4.0", "CC-BY-3.0", "MIT-0", "Zlib"];
/** Licence relevée à la main (`nom@version` exacts) quand le `package.json` n'en déclare pas. */
const DEV_DECLARED = { "css-value@0.0.1": "MIT" };

const start = fileURLToPath(new URL("..", import.meta.url));

/** Licences déclarées par un `package.json` (`license` : chaîne ou `{ type }` ; ou `licenses`). */
function declared(pkg) {
  const one = (l) => (typeof l === "string" ? l : typeof l?.type === "string" ? l.type : null);
  if (pkg.license !== undefined) return [one(pkg.license) ?? "UNKNOWN"];
  if (Array.isArray(pkg.licenses) && pkg.licenses.length > 0) return pkg.licenses.map((l) => one(l) ?? "UNKNOWN");
  return ["UNKNOWN"];
}

/**
 * Paquets installés (`nom@version` ⇒ licences) ; `production` : arbre de production seul. Le
 * paquet de l'application (privé, racine de la liste) n'en fait pas partie.
 */
function packages(production) {
  const args = ["ls", "--all", "--parseable", ...(production ? ["--omit=dev"] : [])];
  const out = execFileSync("npm", args, { cwd: start, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
  const pkgs = {};
  for (const dir of out.split("\n").map((l) => l.trim()).filter((l) => l !== "")) {
    const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
    if (pkg.private === true) continue;
    const id = `${pkg.name}@${pkg.version}`;
    const manual = production ? undefined : DEV_DECLARED[id];
    pkgs[id] = { licenses: manual === undefined ? declared(pkg) : [manual] };
  }
  return pkgs;
}

function nameOf(id) {
  return id.slice(0, id.lastIndexOf("@"));
}

/** Évalue une expression SPDX (`A OR (B AND C)`) ; `ok(id)` dit si une licence seule est admise. */
function satisfies(expression, ok) {
  const tokens = expression.replace(/[()]/g, " $& ").trim().split(/\s+/);
  let pos = 0;
  const primary = () => {
    if (tokens[pos] === "(") {
      pos += 1;
      const v = or();
      pos += 1; // ")"
      return v;
    }
    let id = tokens[pos++] ?? "";
    // `X WITH exception` : la licence avec son exception doit être admise telle quelle.
    if (tokens[pos] === "WITH") {
      id = `${id} WITH ${tokens[pos + 1] ?? ""}`;
      pos += 2;
    }
    return ok(id.replace(/\*$/, ""));
  };
  const and = () => {
    let v = primary();
    while (tokens[pos] === "AND") {
      pos += 1;
      v = primary() && v;
    }
    return v;
  };
  const or = () => {
    let v = and();
    while (tokens[pos] === "OR") {
      pos += 1;
      v = and() || v;
    }
    return v;
  };
  const v = or();
  return v && pos === tokens.length;
}

/** Paquets refusés de `pkgs` ; `extra(name)` : licences admises en plus pour ce paquet. */
function refused(pkgs, extra) {
  const out = [];
  for (const [id, data] of Object.entries(pkgs)) {
    const name = nameOf(id);
    const admitted = new Set([...ALLOWED, ...extra(name)]);
    if (name.startsWith(FONT_PREFIX)) admitted.add(FONT_LICENSE);
    const licenses = [data.licenses ?? "UNKNOWN"].flat().map(String);
    if (!licenses.every((l) => satisfies(l, (one) => admitted.has(one)))) {
      out.push(`${id} : ${licenses.join(", ")}`);
    }
  }
  return out;
}

const production = refused(packages(true), () => []);
const all = refused(packages(false), () => DEV_ONLY);

if (production.length > 0 || all.length > 0) {
  for (const p of production) console.error(`licence refusée (paquet livré) : ${p}`);
  for (const p of all) console.error(`licence refusée : ${p}`);
  process.exit(1);
}
console.log("licences npm : conformes");
