// Manifeste du corpus généré (`corpus/manifest.toml`), lu par les tests du pont et de la fenêtre
// Tauri pour leurs valeurs attendues (jamais recopiées). Lecteur du seul sous-ensemble de TOML que
// le manifeste emploie : tableaux de tables `[[file]]` et `[[file.<liste>]]`, table simple `[file.<nom>]`, une clé par ligne,
// valeurs chaîne, entier (décimal ou 0x…), nombre, booléen, tableau de chaînes ou de nombres ; une table en ligne
// (`{ … }`) est gardée telle quelle, en texte. Une ligne hors de ce sous-ensemble fait échouer la
// lecture : le manifeste a changé de forme, ce lecteur doit suivre.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** Valeur d'une clé du manifeste. */
export type Value = string | number | boolean | string[] | number[];

/** Occurrence attendue d'un indicateur TR 101 290 (`[[file.expect]]`). */
export interface Expect {
  ind: string;
  pid: number;
  packet: number;
  since?: number;
  cause?: string;
}

/** Fichier du manifeste (`[[file]]`) : ses clés, et ses listes `[[file.<liste>]]`. */
export interface ManifestFile {
  name: string;
  file: string;
  frames: number;
  fps: number;
  code_modulo: number;
  features: string[];
  /** MPTS : décalage du numéro incrusté par vidéo, dans l'ordre des programmes (vide = 0 partout). */
  code_offsets: number[];
  /** Toutes les clés, y compris celles qui n'ont pas de champ ci-dessus. */
  keys: Record<string, Value>;
  /** Listes `[[file.<liste>]]`, par nom (`expect`, `inject`, `tr_gap`…). */
  lists: Record<string, Record<string, Value>[]>;
  /** Occurrences attendues (`[[file.expect]]`), dans l'ordre du manifeste. */
  expect: Expect[];
}

const MANIFEST = fileURLToPath(new URL("../../../corpus/manifest.toml", import.meta.url));

/** Valeur TOML d'une ligne (sous-ensemble du manifeste). */
function parseValue(raw: string, where: string): Value {
  if (raw.startsWith('"')) {
    const end = raw.indexOf('"', 1);
    if (end < 0) throw new Error(`${where} : chaîne non fermée`);
    return raw.slice(1, end);
  }
  if (raw.startsWith("[")) {
    const end = raw.indexOf("]");
    if (end < 0) throw new Error(`${where} : tableau non fermé`);
    const body = raw.slice(1, end).trim();
    if (body === "" || body.startsWith('"')) return [...body.matchAll(/"([^"]*)"/g)].map((m) => m[1] ?? "");
    return body.split(",").map((t) => {
      const n = parseValue(t.trim(), where);
      if (typeof n !== "number") throw new Error(`${where} : tableau mêlé « ${raw} »`);
      return n;
    });
  }
  if (raw.startsWith("{")) {
    const end = raw.indexOf("}");
    if (end < 0) throw new Error(`${where} : table en ligne non fermée`);
    return raw.slice(0, end + 1);
  }
  const token = (raw.split("#")[0] ?? "").trim().replace(/_/g, "");
  if (token === "true" || token === "false") return token === "true";
  const n = /^-?0x/i.test(token) ? Number.parseInt(token, 16) : Number(token);
  if (token === "" || Number.isNaN(n)) throw new Error(`${where} : valeur non reconnue « ${raw} »`);
  return n;
}

let cache: Map<string, ManifestFile> | null = null;

/** Fichiers du manifeste, par nom. */
export function manifest(): Map<string, ManifestFile> {
  if (cache !== null) return cache;
  const files = new Map<string, ManifestFile>();
  let current: ManifestFile | null = null;
  let table: Record<string, Value> | null = null;
  for (const [i, line] of readFileSync(MANIFEST, "utf8").split("\n").entries()) {
    const where = `corpus/manifest.toml:${i + 1}`;
    const t = line.trim();
    if (t === "" || t.startsWith("#")) continue;
    const header = /^\[\[file(?:\.([a-z_0-9]+))?\]\]$/.exec(t);
    if (header !== null) {
      const list = header[1];
      if (list === undefined) {
        current = { name: "", file: "", frames: 0, fps: 0, code_modulo: 0, features: [], code_offsets: [], keys: {}, lists: {}, expect: [] };
        table = current.keys;
      } else {
        if (current === null) throw new Error(`${where} : [[file.${list}]] avant tout [[file]]`);
        table = {};
        (current.lists[list] ??= []).push(table);
      }
      continue;
    }
    // Table simple `[file.<nom>]` (une seule par fichier, ex. `two_videos`) : gardée comme liste d'un élément.
    const single = /^\[file\.([a-z_0-9]+)\]$/.exec(t);
    if (single !== null) {
      if (current === null) throw new Error(`${where} : [file.${single[1]}] avant tout [[file]]`);
      table = {};
      (current.lists[single[1] ?? ""] ??= []).push(table);
      continue;
    }
    const kv = /^([a-z_0-9]+)\s*=\s*(.+)$/.exec(t);
    if (kv === null || table === null) throw new Error(`${where} : ligne hors du sous-ensemble lu (« ${t} »)`);
    table[kv[1] ?? ""] = parseValue((kv[2] ?? "").trim(), where);
    if (current !== null && table === current.keys && kv[1] === "name") files.set(String(table["name"]), current);
  }
  for (const f of files.values()) {
    const k = f.keys;
    f.name = String(k["name"]);
    f.file = String(k["file"]);
    f.frames = Number(k["frames"] ?? 0);
    f.fps = Number(k["fps"] ?? 0);
    f.code_modulo = Number(k["code_modulo"] ?? 0);
    const strings = (v: Value | undefined): string[] => (Array.isArray(v) ? v.map(String) : []);
    f.features = strings(k["features"]);
    f.code_offsets = Array.isArray(k["code_offsets"]) ? k["code_offsets"].map(Number) : [];
    f.expect = (f.lists["expect"] ?? []).map((e) => ({
      ind: String(e["ind"]),
      pid: Number(e["pid"]),
      packet: Number(e["packet"]),
      ...(e["since"] === undefined ? {} : { since: Number(e["since"]) }),
      ...(e["cause"] === undefined ? {} : { cause: String(e["cause"]) }),
    }));
  }
  cache = files;
  return files;
}

/** Fichier `name` du manifeste ; absent ⇒ échec explicite. */
export function manifestFile(name: string): ManifestFile {
  const f = manifest().get(name);
  if (f === undefined) throw new Error(`${name} absent de corpus/manifest.toml`);
  return f;
}

/** Occurrences attendues de l'indicateur `ind` (et du PID `pid` s'il est donné), par paquet croissant. */
export function expected(name: string, ind: string, pid?: number): Expect[] {
  return manifestFile(name)
    .expect.filter((e) => e.ind === ind && (pid === undefined || e.pid === pid))
    .sort((a, b) => a.packet - b.packet);
}

/** Découpe d'une entrée HLS (`[file.hls]`) et ses variantes (`[[file.variant]]`), dans l'ordre de la playlist maître. */
export interface HlsLayout {
  segments: number;
  /** Durée de chaque segment, en secondes. */
  segment_s: number;
  /** Segments listés `[premier, dernier]` (inclus) ; absent : tous. */
  listed?: [number, number];
  live: boolean;
  /** `init` : segment d'initialisation d'une variante fMP4/CMAF (`hls_cmaf`), relatif au dossier de l'entrée. */
  variants: { size: string; bitrate: string; init?: string }[];
}

/** Découpe HLS du fichier `name` ; absente (entrée hors HLS) ⇒ échec explicite. */
export function hlsLayout(name: string): HlsLayout {
  const f = manifestFile(name);
  const h = f.lists["hls"]?.[0];
  if (h === undefined) throw new Error(`${name} : [file.hls] absent de corpus/manifest.toml`);
  const listed = h["listed"];
  return {
    segments: Number(h["segments"]),
    segment_s: Number(h["segment_s"]),
    ...(Array.isArray(listed) ? { listed: [Number(listed[0]), Number(listed[1])] as [number, number] } : {}),
    live: h["live"] === true,
    variants: (f.lists["variant"] ?? []).map((v) => ({
      size: String(v["size"]),
      bitrate: String(v["bitrate"]),
      ...(v["init"] === undefined ? {} : { init: String(v["init"]) }),
    })),
  };
}

/** Piste attendue d'une entrée ISO BMFF (`[[file.track]]`), dans l'ordre du `moov`. */
export interface TrackExpected {
  track_id: number;
  /** `handler_type` du `hdlr` (« vide », « soun », « meta »). */
  handler: string;
  /** Nom `ffprobe` du codec, ou format de l'entrée `stsd` (« evte »). */
  codec: string;
  samples: number;
}

/** Pistes attendues du fichier `name` (vide hors ISO BMFF). */
export function tracks(name: string): TrackExpected[] {
  return (manifestFile(name).lists["track"] ?? []).map((t) => ({
    track_id: Number(t["track_id"]),
    handler: String(t["handler"]),
    codec: String(t["codec"]),
    samples: Number(t["samples"]),
  }));
}

/** Fragment seul (`[file.fragment]`) : le segment et ses annexes, relatifs au dossier du corpus. */
export interface FragmentFiles {
  segment: string;
  init: string;
  bad_init: string;
}

/** Fichiers du fragment seul `name` ; absents (entrée d'une autre sorte) ⇒ échec explicite. */
export function fragmentFiles(name: string): FragmentFiles {
  const f = manifestFile(name).lists["fragment"]?.[0];
  if (f === undefined) throw new Error(`${name} : [file.fragment] absent de corpus/manifest.toml`);
  return { segment: String(f["segment"]), init: String(f["init"]), bad_init: String(f["bad_init"]) };
}

/** Representation d'une entrée DASH (`[[file.representation]]`), dans l'ordre du MPD. */
export interface DashRepresentation {
  id: string;
  /** `video` ou `audio`. */
  kind: string;
  /** « `WxH` » (vidéo) ; vide pour l'audio. */
  size: string;
  /** `@bandwidth`, en bit/s. */
  bitrate: number;
  /** Segments de média écrits. */
  segments: number;
}

/** Message de famille `Dash` ou `Mp4` attendu (`[[file.dash_expect]]`) ; liste exhaustive d'une entrée. */
export interface DashExpect {
  id: string;
  /** Occurrences (1 par défaut). */
  count: number;
  /** Chemin de l'élément du MPD, s'il est donné. */
  path?: string;
}

/** Entrée DASH (`[file.dash]`), ses Representations et ses messages attendus. */
export interface DashLayout {
  /** Nom du MPD dans le dossier de l'entrée. */
  mpd: string;
  /** `template_number`, `template_time`, `timeline_number`, `list`, `single_file` ou `mixed`. */
  addressing: string;
  periods: number;
  dynamic: boolean;
  representations: DashRepresentation[];
  expects: DashExpect[];
}

/** Entrée DASH `name` ; absente (entrée d'une autre sorte) ⇒ échec explicite. */
export function dashLayout(name: string): DashLayout {
  const f = manifestFile(name);
  const d = f.lists["dash"]?.[0];
  if (d === undefined) throw new Error(`${name} : [file.dash] absent de corpus/manifest.toml`);
  return {
    mpd: String(d["mpd"]),
    addressing: String(d["addressing"]),
    periods: Number(d["periods"]),
    dynamic: d["dynamic"] === true,
    representations: (f.lists["representation"] ?? []).map((r) => ({
      id: String(r["id"]),
      kind: String(r["kind"]),
      size: r["size"] === undefined ? "" : String(r["size"]),
      bitrate: Number(r["bitrate"]),
      segments: Number(r["segments"]),
    })),
    expects: (f.lists["dash_expect"] ?? []).map((x) => ({
      id: String(x["id"]),
      count: x["count"] === undefined ? 1 : Number(x["count"]),
      ...(x["path"] === undefined ? {} : { path: String(x["path"]) }),
    })),
  };
}
