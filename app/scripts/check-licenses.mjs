// Licences des paquets npm de l'interface (`npm run licenses`), lues par license-checker-rseidelsohn.
//
// Liste admise (Global Constraints de M6a) : MIT, ISC, Apache-2.0, BSD-2-Clause, BSD-3-Clause, 0BSD,
// CC0-1.0, BlueOak-1.0.0, MPL-2.0, Python-2.0, Unlicense ; OFL-1.1 pour les seules polices
// (`@fontsource/*`).
//
// Outils de développement seulement (paquets hors de l'arbre de production, jamais livrés) :
// CC-BY-4.0 et MIT-0 admis en plus (décision du porteur pour M6a : données et outillage de
// construction courants, par exemple `caniuse-lite` et `@csstools/*`) ; CC-BY-3.0 admis pour les
// seules données SPDX nommées ci-dessous, dépendances du vérificateur de licences lui-même.
//
// L'option `--onlyAllow` de l'outil compare par sous-chaîne (« MIT » y admet « MIT-0 », et toute
// expression qui mentionne une licence admise) : les expressions SPDX sont donc évaluées ici
// (`OR` : l'une admise suffit ; `AND` : toutes admises ; une liste de licences : toutes admises).
import { init } from "license-checker-rseidelsohn";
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
const DEV_ONLY = ["CC-BY-4.0", "MIT-0"];
/** Exceptions nommées (outils de développement) : paquet ⇒ licence supplémentaire admise. */
const DEV_NAMED = new Map([
  ["spdx-exceptions", "CC-BY-3.0"],
  ["spdx-ranges", "CC-BY-3.0"],
]);

const start = fileURLToPath(new URL("..", import.meta.url));

/** Paquets installés (`nom@version` ⇒ données) ; `production` : arbre de production seul. */
function packages(production) {
  return new Promise((resolve, reject) => {
    init({ start, production, excludePrivatePackages: true }, (err, pkgs) => {
      if (err) reject(err);
      else resolve(pkgs);
    });
  });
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

const production = refused(await packages(true), () => []);
const all = refused(await packages(false), (name) => [
  ...DEV_ONLY,
  ...(DEV_NAMED.has(name) ? [DEV_NAMED.get(name)] : []),
]);

if (production.length > 0 || all.length > 0) {
  for (const p of production) console.error(`licence refusée (paquet livré) : ${p}`);
  for (const p of all) console.error(`licence refusée : ${p}`);
  process.exit(1);
}
console.log("licences npm : conformes");
