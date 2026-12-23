// Aides de l'arbre des boîtes (BoxTree.dc.html, UI.BOX.01) : famille d'une boîte (pastille et
// carte, `--box-*` de tokens.css), état en mots (Q3 · A), clés des niveaux, valeurs des champs,
// saisie de « Aller à », lien d'une ligne de table vers son image.
import type { BoxKnownName, BoxStateName, BoxView, MsgRef, ParamValue, Severity } from "@contract";
import { formatHex } from "../../format/pid";
import { formatInt } from "../../i18n/format";
import type { LedState } from "../Led/Led";

/** Famille d'une boîte : couleur de sa pastille (`--box-<famille>`), jamais une couleur d'état. */
export type BoxFamily = "file" | "meta" | "track" | "frag" | "media" | "event" | "protect" | "none";

const FAMILIES: Record<Exclude<BoxFamily, "none">, readonly string[]> = {
  file: ["ftyp", "styp", "free", "skip", "sidx", "ssix", "prft", "mfra", "tfra", "mfro", "pdin", "wide"],
  meta: ["moov", "mvhd", "udta", "meta", "ilst", "kind", "elng", "uuid", "hdlr", "iods", "cprt", "keys", "data", "name", "titl"],
  track: [
    "trak", "tkhd", "tref", "edts", "elst", "mdia", "mdhd", "minf", "vmhd", "smhd", "nmhd", "sthd", "dinf", "dref", "url ", "urn ",
    "stbl", "stsd", "stts", "ctts", "cslg", "stss", "stps", "sdtp", "stsz", "stz2", "stsc", "stco", "co64", "sgpd", "sbgp", "subs",
    "avc1", "avc3", "hvc1", "hev1", "avcC", "hvcC", "mp4a", "esds", "ac-3", "ec-3", "dac3", "dec3", "colr", "pasp", "btrt", "clap",
  ],
  frag: ["mvex", "mehd", "trex", "trep", "moof", "mfhd", "traf", "tfhd", "tfdt", "trun"],
  media: ["mdat", "idat"],
  event: ["emsg", "emib", "emeb"],
  protect: ["sinf", "frma", "schm", "schi", "tenc", "pssh", "senc", "saiz", "saio", "encv", "enca"],
};

const FAMILY_OF = new Map<string, BoxFamily>(
  Object.entries(FAMILIES).flatMap(([family, kinds]) => kinds.map((k) => [k, family as BoxFamily] as const)),
);

/** Famille de la boîte `kind` ; `none` pour un type hors de cette liste. */
export function familyOf(kind: string): BoxFamily {
  return FAMILY_OF.get(kind) ?? "none";
}

/** Boîte qui porte un événement (losange). */
export function isEventBox(kind: string): boolean {
  return familyOf(kind) === "event";
}

/**
 * État en mots d'une boîte (Q3 · A) : `null` pour une boîte décodée sans défaut (sans marque) ;
 * sinon la clé `box-state-<état>` (« octets », « inconnue », « tronquée », « déborde »,
 * « invalide », « limite »).
 */
export type StateWord = "recognized" | "unknown" | "truncated" | "overflow" | "invalid" | "limit";

export function stateWord(state: BoxStateName, known: BoxKnownName): StateWord | null {
  switch (state) {
    case "truncated":
      return "truncated";
    case "overflow":
      return "overflow";
    case "invalid":
      return "invalid";
    case "limit_reached":
      return "limit";
    default:
      return known === "unknown" ? "unknown" : known === "recognized" ? "recognized" : null;
  }
}

/** États qui sont un défaut (pastille rouge). */
export function isFaultWord(w: StateWord | null): boolean {
  return w === "truncated" || w === "overflow" || w === "invalid";
}

export const LED_OF_SEVERITY: Record<Severity, LedState> = { error: "err", warning: "warn", info: "info" };

/** Clé d'un chemin de boîtes (« 2/1/0 ») ; « » pour la racine de la portée. */
export function pathKey(path: readonly number[]): string {
  return path.join("/");
}

/** Valeur d'un champ ou d'une cellule de table, à l'écriture de l'interface. */
export function formatParam(v: ParamValue, l: "fr" | "en", upper: boolean): string {
  switch (v.type) {
    case "int":
    case "uint":
      return formatInt(v.value, l);
    case "pid":
      return formatHex(v.value, 4, upper);
    case "text":
      return v.value;
  }
}

/** Valeur entière d'une cellule (`null` : texte). */
export function intOf(v: ParamValue | undefined): number | null {
  return v !== undefined && (v.type === "int" || v.type === "uint") ? v.value : null;
}

/** Paramètre entier d'une note (`box-note-track` : `id`, `box-note-samples` : `count`). */
export function noteInt(note: MsgRef | null, id: string, param: string): number | null {
  if (note === null || note.id !== id) return null;
  const p = note.params.find(([k]) => k === param)?.[1];
  return intOf(p);
}

/** Cible de « Aller à » : offset (0x… ou décimal) ou instant hh:mm:ss[.mmm] ; `null` : illisible. */
export type GotoInput = { type: "offset"; offset: number } | { type: "time"; time_s: number };

export function parseGoto(text: string): GotoInput | null {
  const s = text.trim().replace(/[\s\u00a0\u202f]/g, "");
  if (/^0x[0-9a-f]+$/i.test(s)) return { type: "offset", offset: Number.parseInt(s.slice(2), 16) };
  if (/^[0-9]+$/.test(s)) return { type: "offset", offset: Number.parseInt(s, 10) };
  const m = /^(?:(\d+):)?(\d{1,2}):(\d{1,2}(?:[.,]\d+)?)$/.exec(s);
  if (m === null) return null;
  const h = Number(m[1] ?? "0");
  const min = Number(m[2]);
  const sec = Number((m[3] ?? "0").replace(",", "."));
  if (min >= 60 || sec >= 60) return null;
  return { type: "time", time_s: h * 3600 + min * 60 + sec };
}

/** Étiquette d'une boîte dans le fil d'Ariane : son type, son rang parmi les sœurs de même type s'il est non nul. */
export function crumbOf(box: BoxView, siblings: readonly BoxView[]): string {
  let rank = 0;
  for (const s of siblings) {
    if (s.path.at(-1) === box.path.at(-1)) break;
    if (s.kind === box.kind) rank++;
  }
  return rank === 0 ? box.kind : `${box.kind}[${rank}]`;
}

/** Chemin d'un message abrégé au milieu (« moov/trak[1]/…/stsz ») ; entier en infobulle. */
export function shortBoxPath(path: string): string {
  const parts = path.split("/");
  return parts.length <= 4 ? path : [parts[0], parts[1], "…", parts.at(-1)].join("/");
}

/** Octets d'une chaîne hexadécimale du moteur (`BoxBytes.hex`). */
export function bytesOfHex(hex: string): Uint8Array {
  const out = new Uint8Array(hex.length >> 1);
  for (let i = 0; i < out.length; i++) out[i] = Number.parseInt(hex.slice(2 * i, 2 * i + 2), 16);
  return out;
}
