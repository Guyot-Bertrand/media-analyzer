// Modèle pur de la fenêtre d'ouverture : filtres, tri, chemins et saisie au clavier. Aucune
// dépendance au DOM ni au pont, pour se tester sans rendu.
import type { DirEntry } from "../../api/types";
import { normalizeExtension } from "../../settings/extensions";

/** Extensions ouvrables fixes ; les clés de `settings.formats.extensions` s'y ajoutent. */
export const OPENABLE_EXTENSIONS: readonly string[] = [
  "ts",
  "m2ts",
  "mts",
  "tts",
  "trp",
  "h264",
  "264",
  "avc",
  "h265",
  "265",
  "hevc",
  "m2v",
  "mpv",
  "es",
  // ISO BMFF (M8b) : MP4, MOV, fMP4/CMAF ; HLS (M8a) ; DASH (M8d).
  "mp4",
  "mov",
  "m4a",
  "m4v",
  "m4s",
  "cmfv",
  "cmfa",
  "m3u8",
  "mpd",
];

/** Extension après le dernier « . », sans casse ; vide si le nom n'en a pas. */
function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : normalizeExtension(name.slice(dot + 1));
}

export function isOpenable(name: string, remembered: readonly string[]): boolean {
  const ext = extensionOf(name);
  if (ext === "") return false;
  return OPENABLE_EXTENSIONS.includes(ext) || remembered.some((r) => normalizeExtension(r) === ext);
}

export interface Filter {
  showAll: boolean;
  showHidden: boolean;
  remembered: readonly string[];
}

/** Les dossiers sont toujours gardés (sauf cachés) ; les fichiers doivent être ouvrables. */
export function visibleEntries(entries: readonly DirEntry[], f: Filter): DirEntry[] {
  return entries.filter((e) => {
    if (!f.showHidden && e.name.startsWith(".")) return false;
    return e.isDir || f.showAll || isOpenable(e.name, f.remembered);
  });
}

export type SortKey = "name" | "size" | "date";
export interface Sort {
  key: SortKey;
  descending: boolean;
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** Dossiers avant fichiers dans les deux sens ; valeurs inconnues (`null`) toujours en dernier. */
export function sortEntries(entries: readonly DirEntry[], s: Sort): DirEntry[] {
  const sign = s.descending ? -1 : 1;
  const value = (e: DirEntry) => (s.key === "size" ? e.size : e.modifiedMs);
  return [...entries].sort((a, b) => {
    if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
    if (s.key === "name") return sign * collator.compare(a.name, b.name);
    const va = value(a);
    const vb = value(b);
    if (va !== vb) {
      if (va === null) return 1;
      if (vb === null) return -1;
      return sign * (va - vb);
    }
    return collator.compare(a.name, b.name);
  });
}

export interface Crumb {
  label: string;
  path: string;
}

/** Fil d'Ariane d'un chemin absolu : la racine puis chaque dossier. */
export function crumbs(dir: string): Crumb[] {
  const out: Crumb[] = [{ label: "/", path: "/" }];
  let path = "";
  for (const part of dir.split("/").filter((p) => p !== "")) {
    path += `/${part}`;
    out.push({ label: part, path });
  }
  return out;
}

export function parentOf(dir: string): string | null {
  const parts = dir.split("/").filter((p) => p !== "");
  if (parts.length === 0) return null;
  return parts.length === 1 ? "/" : `/${parts.slice(0, -1).join("/")}`;
}

export function joinPath(dir: string, name: string): string {
  return dir.endsWith("/") ? `${dir}${name}` : `${dir}/${name}`;
}

/**
 * Chemin de dossier sans « / » final (sauf la racine). Absolu : « . » et « .. » résolus, jamais
 * au-dessus de la racine ; relatif (refusé par l'hôte) : seul le « / » final est retiré.
 */
export function normDir(path: string): string {
  if (!path.startsWith("/")) {
    const d = path.replace(/\/+$/, "");
    return d === "" ? "/" : d;
  }
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }
  return `/${parts.join("/")}`;
}

/** Dossier d'un chemin de fichier ; la racine pour un fichier à la racine. */
export function dirOfFile(path: string): string {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

/** 1re entrée à partir de `from` (en bouclant) dont le nom commence par `buffer`, sans casse. */
export function typeAhead(entries: readonly DirEntry[], buffer: string, from: number): number {
  const n = entries.length;
  if (n === 0 || buffer === "") return -1;
  const needle = buffer.toLowerCase();
  for (let k = 0; k < n; k++) {
    const i = (((from + k) % n) + n) % n;
    if (entries[i]!.name.toLowerCase().startsWith(needle)) return i;
  }
  return -1;
}
