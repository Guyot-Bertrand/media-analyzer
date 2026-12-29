// Chemin proposé pour l'export de diagnostic (DIAG.EXPORT.01) : `diagnostic.txt`, puis `diagnostic-2.txt`…
// Le fichier est fait pour être envoyé : son nom ne reprend jamais celui du fichier ouvert.
//
// Un nom n'est dit libre que d'après la liste lue du dossier : `Host.stat` rend « absent » aussi pour un
// chemin illisible, et l'export remplace sans avertir. Dossier muet, illisible ou à la liste coupée : le
// dossier personnel sert à sa place ; sans lui non plus, le nom est rendu comme non vérifié.
import type { Host } from "../../api/types";

/** Attente au plus de la liste d'un dossier : l'un d'eux qui ne répond pas ne retient pas l'export. */
export const NAMING_MS = 3000;

export interface DiagnosticName {
  path: string;
  /** `home` : le dossier voulu n'a pas pu être lu ; `unchecked` : aucun ne l'a été, un fichier peut porter ce nom. */
  note: "home" | "unchecked" | null;
}

/** Dossier d'un chemin absolu, `/` final compris ; `null` pour une URL ou un chemin inconnu. */
export function localFolder(path: string | null): string | null {
  return path?.startsWith("/") === true ? path.slice(0, path.lastIndexOf("/") + 1) : null;
}

/** Premier chemin libre de `folder` ; `null` : dossier illisible, ou lu en partie. */
async function freeIn(host: Host, folder: string): Promise<string | null> {
  const read = await host.list(folder);
  if (!read.ok || read.listing.truncated) return null;
  const taken = new Set(read.listing.entries.map((e) => e.name));
  let name = "diagnostic.txt";
  for (let n = 2; taken.has(name); n++) name = `diagnostic-${n}.txt`;
  return `${folder}${name}`;
}

/** Ce que rend `work` en `NAMING_MS` ; `null` au-delà, ou en échec. */
function inTime(work: Promise<string | null>): Promise<string | null> {
  let timer = 0;
  const late = new Promise<null>((resolve) => {
    timer = window.setTimeout(() => resolve(null), NAMING_MS);
  });
  return Promise.race([work.catch(() => null), late]).finally(() => window.clearTimeout(timer));
}

/** Chemin à proposer pour `folder` (`null` : inconnu), rendu en deux fois `NAMING_MS` au plus. */
export async function proposeDiagnostic(host: Host, folder: string | null): Promise<DiagnosticName> {
  const wanted = folder === null ? null : await inTime(freeIn(host, folder));
  if (wanted !== null) return { path: wanted, note: null };
  let home: string | null = null;
  const search = async (): Promise<string | null> => {
    const dir = await host.home();
    if (dir === null) return null;
    home = `${dir.replace(/\/+$/, "")}/`;
    return freeIn(host, home);
  };
  const atHome = await inTime(search());
  if (atHome !== null) return { path: atHome, note: folder === null ? null : "home" };
  return { path: `${home ?? folder ?? "/"}diagnostic.txt`, note: "unchecked" };
}
