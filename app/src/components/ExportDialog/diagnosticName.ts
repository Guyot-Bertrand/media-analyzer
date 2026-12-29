// Chemin proposé pour l'export de diagnostic (DIAG.EXPORT.01) : `diagnostic.txt`, puis `diagnostic-2.txt`…
// Le fichier est fait pour être envoyé : son nom ne reprend jamais celui du fichier ouvert.
import type { Host } from "../../api/types";

/** Noms essayés au plus ; au-delà, le suivant est proposé sans être vérifié. */
const NAMES = 100;

/** Attente au plus de l'hôte : un dossier qui ne répond pas ne retient pas l'export. */
export const NAMING_MS = 3000;

function nameOf(n: number): string {
  return n === 1 ? "diagnostic.txt" : `diagnostic-${n}.txt`;
}

/** Dossier d'un chemin absolu, `/` final compris ; `null` pour une URL ou un chemin inconnu. */
export function localFolder(path: string | null): string | null {
  return path?.startsWith("/") === true ? path.slice(0, path.lastIndexOf("/") + 1) : null;
}

/** Premier chemin libre de `folder` (`null` : le dossier personnel, à défaut la racine). */
async function search(host: Host, folder: string | null): Promise<string> {
  let dir = folder;
  if (dir === null) {
    const home = await host.home().catch(() => null);
    dir = home === null ? "/" : `${home.replace(/\/+$/, "")}/`;
  }
  for (let n = 1; n <= NAMES; n++) {
    const path = `${dir}${nameOf(n)}`;
    // État illisible : proposé tel quel, l'écriture dira ce qui ne va pas.
    if ((await host.stat(path).catch(() => null)) === null) return path;
  }
  return `${dir}${nameOf(NAMES + 1)}`;
}

/** Chemin à proposer, rendu en `NAMING_MS` au plus. */
export function proposeDiagnostic(host: Host, folder: string | null): Promise<string> {
  let timer = 0;
  const late = new Promise<string>((resolve) => {
    timer = window.setTimeout(() => resolve(`${folder ?? "/"}${nameOf(1)}`), NAMING_MS);
  });
  return Promise.race([search(host, folder), late]).finally(() => window.clearTimeout(timer));
}
