// Lignes de l'arbre de structure (StructureTree.dc.html), tirées de la réponse `structure` du
// moteur sans rien recalculer : ordre et rangement des nœuds du moteur (un PID hors programme reste
// où le moteur le met), état agrégé du moteur. Seul ajout : la ligne du PID porteur du PCR d'un
// programme quand ce PID n'est pas un de ses flux (PCR sur PID dédié, STRUCT.TREE.02) ; elle n'a
// pas d'état propre (ses messages comptent dans celui du programme).
import type { NodeKind, NodeState, StructureNode } from "@contract";
import { formatInt, formatTrimmed } from "../../i18n/format";
import type { LedState } from "../Led/Led";

/** PID nul (ISO/IEC 13818-1 §2.4.3.3) : un PCR_PID de 0x1FFF dit « aucun PCR ». */
export const NULL_PID = 0x1fff;

/** PID fixés par les normes (ISO/IEC 13818-1 tableau 2-3, ETSI EN 300 468 §5.1.3). */
const TABLE_PIDS: Record<string, number> = { pat: 0x0000, cat: 0x0001, sdt: 0x0011 };

/** Taille des paquets d'un TTS : 188 octets de TS précédés d'un horodatage de 4 octets. */
const TTS_PACKET_SIZE = 192;

/** Vrai quand la racine rendue par le moteur est un flux de transport à paquets de 192 octets (TTS). */
export function isTts(root: StructureNode | null): boolean {
  return root !== null && root.kind.type === "transport_stream" && root.kind.packet_size === TTS_PACKET_SIZE;
}

/** Icônes de la maquette (tracés 24 × 24). */
export const TREE_ICONS = {
  ts: "M12 3l9 5-9 5-9-5zM3 13l9 5 9-5",
  table: "M5 4h14v16H5zM9 8h6M9 12h6M9 16h4",
  prog: "M3 5h18v12H3zM8 21h8M12 17v4",
  video: "M3 6h13v12H3zM16 10l5-3v10l-5-3",
  audio: "M9 18V6l10-2v12M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM19 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  sub: "M3 5h18v14H3zM7 13h4M13 13h4M7 16h10",
  data: "M4 6h16M4 12h16M4 18h10",
  // MPD (M8d) ; les icônes d'un manifeste HLS restent celles d'avant.
  manifest: "M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h6",
  period: "M4 6h16v12H4zM8 3v6M16 3v6M4 10h16",
  representation: "M4 5h16v4H4zM4 11h16v4H4zM4 17h10v3H4z",
  event: "M12 3l6 9-6 9-6-9z",
} as const;

/** Cadenas du contenu chiffré (tracé 24 × 24) : anse puis corps. */
export const LOCK_PATH = "M8 11V8a4 4 0 0 1 8 0v3M6 11h12v9H6z";

/** Écusson barré de la marque « certificat ignoré » (tracé 24 × 24, Systeme.dc.html). */
export const CERT_IGNORED_PATH = "M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6zM4 4l16 16";

/** Ondes de la marque « direct » d'un MPD (tracé 24 × 24). */
export const LIVE_PATH =
  "M12 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM8 8a6 6 0 0 0 0 8M16 8a6 6 0 0 1 0 8M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14";

export type TreeIcon = keyof typeof TREE_ICONS;

export interface TreeRow {
  /** Identifiant du nœud du moteur ; `<programme>/pcr` pour la ligne d'un PCR dédié. */
  id: string;
  depth: number;
  parent: string | null;
  /** Nœud du moteur ; `null` pour la ligne d'un PCR dédié. */
  node: StructureNode | null;
  /** Programme du PCR dédié (ligne `<programme>/pcr`). */
  pcrOf: StructureNode | null;
  hasChildren: boolean;
  expanded: boolean;
  /** PID affiché (flux, PMT d'un programme, tables PSI/SI, PCR dédié). */
  pid: number | null;
  icon: TreeIcon;
  /** Flux sélectionnable : PID et piste vidéo analysée (sinon `null`). */
  stream: { pid: number | null; video: number | null } | null;
  /** Flux reconnu mais non analysé (libellé générique, style grisé). */
  notAnalysed: boolean;
  /** Porte le PCR de son programme. */
  pcr: boolean;
  /** Programme : place de son PCR quand aucun de ses flux ne le porte. */
  pcrPlace: PcrPlace | null;
  /** Piste dont le `track_ID` est déjà celui d'une ligne précédente (autre segment d'initialisation). */
  repeated: boolean;
}

/**
 * Flux dont le moteur n'analyse que le transport (`analysis: "transport"`, STRUCT.TREE.04) :
 * l'analyse détaillée de son contenu n'est pas prise en charge. Le moteur le dit, l'interface ne
 * le déduit jamais du codec.
 */
export function isNotAnalysed(node: StructureNode): boolean {
  return node.kind.type === "stream" && node.kind.analysis === "transport";
}

function iconOf(node: StructureNode): TreeIcon {
  const k = node.kind;
  switch (k.type) {
    case "manifest":
      return k.format === "dash" ? "manifest" : "ts";
    case "period":
      return "period";
    case "transport_stream":
    case "other":
    case "bmff":
    case "movie":
    case "init_segment":
      return "ts";
    case "track":
      switch (k.kind.type) {
        case "video":
          return "video";
        case "audio":
          return "audio";
        case "subtitles":
        case "teletext":
          return "sub";
        default:
          return "data";
      }
    case "adaptation_set":
      switch (k.content) {
        case "video":
        case "audio":
          return k.content;
        case "text":
          return "sub";
        default:
          return "data";
      }
    case "dash_representation":
      return "representation";
    case "event_stream":
      return "event";
    case "variant":
      return k.dash == null ? "video" : "representation";
    case "rendition":
      if (k.dash != null) return "representation";
      return k.kind === "audio" ? "audio" : k.kind === "video" ? "video" : "sub";
    case "pat":
    case "cat":
    case "sdt":
      return "table";
    case "program":
      return "prog";
    case "raw_es":
      return "video";
    case "stream":
      switch (k.kind.type) {
        case "video":
          return "video";
        case "audio":
          return "audio";
        case "subtitles":
        case "teletext":
          return "sub";
        default:
          return "data";
      }
  }
}

function pidOf(node: StructureNode): number | null {
  const k = node.kind;
  switch (k.type) {
    case "stream":
      return k.pid;
    case "program":
      return k.pmt_pid;
    case "pat":
    case "cat":
    case "sdt":
      return TABLE_PIDS[k.type] ?? null;
    default:
      return null;
  }
}

/** Où est porté le PCR d'un programme dont aucun flux ne porte le PCR_PID. */
export type PcrPlace =
  /** PID dédié, ni PMT ni flux d'un programme : ligne ajoutée sous le programme. */
  | { type: "dedicated"; pid: number }
  /** PID de la PMT du programme : badge sur le programme, aucune ligne en double. */
  | { type: "pmt"; pid: number }
  /** Flux d'un autre programme : dit sur la ligne d'information du programme. */
  | { type: "other_program"; pid: number; program: number };

/** Programme de chaque PID de flux de l'arbre (premier programme qui le liste). */
export function streamPrograms(root: StructureNode): Map<number, number> {
  const out = new Map<number, number>();
  const visit = (node: StructureNode, program: number | null): void => {
    const k = node.kind;
    const here = k.type === "program" ? k.program : program;
    if (k.type === "stream" && here !== null && !out.has(k.pid)) out.set(k.pid, here);
    for (const c of node.children) visit(c, here);
  };
  visit(root, null);
  return out;
}

/**
 * PCR d'un programme quand aucun de ses flux ne porte son PCR_PID (`null` : porté par un de ses
 * flux, ou aucun PCR) ; `streams` : programme de chaque PID de flux ([`streamPrograms`]).
 */
export function pcrPlace(program: StructureNode, streams: ReadonlyMap<number, number>): PcrPlace | null {
  const k = program.kind;
  if (k.type !== "program" || k.pcr_pid === null || k.pcr_pid === NULL_PID) return null;
  const pcr = k.pcr_pid;
  if (program.children.some((c) => c.kind.type === "stream" && c.kind.pid === pcr)) return null;
  if (pcr === k.pmt_pid) return { type: "pmt", pid: pcr };
  const other = streams.get(pcr);
  if (other !== undefined) return { type: "other_program", pid: pcr, program: other };
  return { type: "dedicated", pid: pcr };
}

/**
 * Lignes visibles de l'arbre, parent avant enfants, dans l'ordre du moteur ; les enfants d'un nœud
 * replié (`collapsed`) sont omis. Un identifiant déjà vu (deux segments d'initialisation d'un MPD à
 * plusieurs Period ont chacun leur piste 1) prend celui de son parent en tête ; l'arbre entier est
 * parcouru, replis compris : un identifiant n'en dépend jamais.
 */
export function treeRows(root: StructureNode, collapsed: ReadonlySet<string>): TreeRow[] {
  const rows: TreeRow[] = [];
  const streams = streamPrograms(root);
  const seen = new Set<string>();
  const tracks = new Set<number>();
  const visit = (node: StructureNode, depth: number, parent: string | null, shown: boolean): void => {
    const k = node.kind;
    const id = seen.has(node.id) && parent !== null ? `${parent}/${node.id}` : node.id;
    seen.add(id);
    const place = pcrPlace(node, streams);
    const pcrPid = place?.type === "dedicated" ? place.pid : null;
    const hasChildren = node.children.length > 0 || pcrPid !== null;
    const expanded = hasChildren && !collapsed.has(id);
    let stream: TreeRow["stream"] = null;
    // Piste vidéo du moteur seulement pour un flux qu'il dit indexé.
    if (k.type === "stream") stream = { pid: k.pid, video: k.analysis === "indexed" ? k.video : null };
    else if (k.type === "raw_es") stream = { pid: null, video: k.video };
    // Piste MP4 (M8b) : son track_ID tient lieu de PID.
    else if (k.type === "track") stream = { pid: k.track_id, video: k.video };
    const repeated = k.type === "track" && tracks.has(k.track_id);
    if (k.type === "track") tracks.add(k.track_id);
    if (!shown) {
      for (const child of node.children) visit(child, depth + 1, id, false);
      return;
    }
    rows.push({
      id,
      depth,
      parent,
      node,
      pcrOf: null,
      hasChildren,
      expanded,
      pid: pidOf(node),
      icon: iconOf(node),
      stream,
      notAnalysed: isNotAnalysed(node),
      pcr: (k.type === "stream" && k.carries_pcr) || place?.type === "pmt",
      pcrPlace: place,
      repeated,
    });
    for (const child of node.children) visit(child, depth + 1, id, expanded);
    if (expanded && pcrPid !== null) {
      rows.push({
        id: `${id}/pcr`,
        depth: depth + 1,
        parent: id,
        node: null,
        pcrOf: node,
        hasChildren: false,
        expanded: false,
        pid: pcrPid,
        icon: "data",
        stream: null,
        notAnalysed: false,
        pcr: true,
        pcrPlace: null,
        repeated: false,
      });
    }
  };
  visit(root, 0, null, true);
  return rows;
}

/** Programmes, flux élémentaires, tables PSI/SI, variantes, rendus et pistes MP4 de l'arbre (pied du panneau). */
export function treeCounts(root: StructureNode): {
  programs: number;
  streams: number;
  tables: number;
  variants: number;
  renditions: number;
  tracks: number;
} {
  const out = { programs: 0, streams: 0, tables: 0, variants: 0, renditions: 0, tracks: 0 };
  const visit = (node: StructureNode): void => {
    switch (node.kind.type) {
      case "program":
        out.programs += 1;
        break;
      case "stream":
        out.streams += 1;
        break;
      case "pat":
      case "cat":
      case "sdt":
        out.tables += 1;
        break;
      case "variant":
        out.variants += 1;
        break;
      case "rendition":
        out.renditions += 1;
        break;
      case "track":
        out.tracks += 1;
        break;
      default:
        break;
    }
    node.children.forEach(visit);
  };
  visit(root);
  return out;
}

/** LED d'un état agrégé du moteur. */
export const LED_OF_STATE: Record<NodeState, LedState> = {
  error: "err",
  warning: "warn",
  ok: "ok",
  pending: "run",
};

/**
 * LED d'une ligne : l'état agrégé du moteur ; aucune pour la ligne d'un PCR dédié. Une variante dont
 * la playlist est injoignable est en erreur, même si le moteur ne lui compte aucun message.
 */
export function rowLed(row: TreeRow): LedState | null {
  if (row.node === null) return null;
  if (row.node.kind.type === "variant" && row.node.kind.error !== null) return "err";
  return LED_OF_STATE[row.node.state];
}

/**
 * Variantes et rendus d'un manifeste, dans l'ordre du moteur : enfants directs en HLS, sous leur
 * `AdaptationSet` en DASH.
 */
export function ottNodes(manifest: StructureNode): StructureNode[] {
  return manifest.children.flatMap((c) =>
    c.kind.type === "variant" || c.kind.type === "rendition"
      ? [c]
      : c.kind.type === "period" || c.kind.type === "adaptation_set"
        ? ottNodes(c)
        : [],
  );
}

/** Variante ou rendu analysé d'un manifeste, ou `null`. */
export function analyzedOf(manifest: StructureNode): StructureNode | null {
  return ottNodes(manifest).find((c) => (c.kind.type === "variant" || c.kind.type === "rendition") && c.kind.analyzed) ?? null;
}

/** Representation audio d'un MPD (rendu ; DASH.VAR.03). */
export function isDashRendition(node: StructureNode | null): node is StructureNode {
  return node?.kind.type === "rendition" && node.kind.dash != null;
}

type Variant = Extract<NodeKind, { type: "variant" }>;

/** Débit d'une variante : « 6 Mb/s », « 800 kb/s » (unités normatives, jamais traduites). */
export function bandwidthLabel(bits: number, l: "fr" | "en"): string {
  return bits >= 1_000_000 ? `${formatTrimmed(bits / 1_000_000, l)} Mb/s` : `${formatInt(Math.round(bits / 1000), l)} kb/s`;
}

/**
 * Libellé technique d'une variante : « 1080p · 6 Mb/s · avc1.640028 » ; ce que le manifeste ne dit
 * pas est omis (`null` si rien n'est dit : l'interface donne alors le numéro).
 */
export function variantLabel(k: Variant, l: "fr" | "en"): string | null {
  const parts: string[] = [];
  if (k.resolution !== null) parts.push(`${k.resolution[1]}p`);
  if (k.bandwidth !== null) parts.push(bandwidthLabel(k.bandwidth, l));
  if (k.codecs !== null && k.codecs !== "") parts.push(k.codecs);
  return parts.length === 0 ? null : parts.join(" · ");
}

/** Durée en secondes pour une ligne d'information : « 45 s », « 4 min 30 », « 1 h 05 ». */
export function durationLabel(seconds: number): { text: string } {
  const total = Math.max(0, Math.round(seconds));
  if (total < 60) return { text: `${total} s` };
  const two = (v: number): string => String(v).padStart(2, "0");
  if (total < 3600) {
    const m = Math.floor(total / 60);
    const s = total % 60;
    return { text: s === 0 ? `${m} min` : `${m} min ${two(s)}` };
  }
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  return { text: m === 0 ? `${h} h` : `${h} h ${two(m)}` };
}

/**
 * Contenu chiffré du fichier ouvert : manifeste à clé, variante analysée chiffrée, ou piste MP4
 * chiffrée (M8b, F32 ; un MP4 ou une variante fMP4) : marque de la barre d'état.
 */
export function isEncrypted(root: StructureNode | null): boolean {
  if (root === null) return false;
  const visit = (node: StructureNode): boolean => {
    const k = node.kind;
    if (k.type === "manifest" && k.encrypted) return true;
    if (k.type === "variant" && k.analyzed && k.encrypted) return true;
    if (k.type === "track" && k.encrypted) return true;
    return node.children.some(visit);
  };
  return visit(root);
}

/** Flux de l'arbre pour le rail replié (STRUCT.TREE.08) : toutes les lignes de flux, repliées ou non. */
export function streamRows(root: StructureNode): TreeRow[] {
  return treeRows(root, new Set()).filter((r) => r.stream !== null);
}

/** Nœuds MP4 de l'arbre (M8b) : racine `bmff`, film, segment d'initialisation, piste. */
export function isMp4Node(node: StructureNode): boolean {
  const type = node.kind.type;
  return type === "bmff" || type === "movie" || type === "init_segment" || type === "track";
}

/**
 * Source ISO BMFF de l'arbre (onglets, vue Transport, panneau Données) : `mp4`, `fmp4` (fragmenté
 * local), `fragment` (fragment seul), `cmaf` (variante analysée d'un manifeste dont les segments
 * sont en fMP4 : un segment d'initialisation sous elle) ; `null` : ni l'un ni l'autre.
 */
export function bmffSource(root: StructureNode | null): "mp4" | "fmp4" | "fragment" | "cmaf" | null {
  if (root === null) return null;
  const k = root.kind;
  if (k.type === "bmff") return k.kind === "fragment" ? "fragment" : k.kind === "fragmented" ? "fmp4" : "mp4";
  if (k.type !== "manifest") return null;
  const analyzed = analyzedOf(root);
  return analyzed?.kind.type === "variant" && analyzed.children.some((c) => c.kind.type === "init_segment") ? "cmaf" : null;
}

/** Durée en secondes sous la forme « 00:30:00.000 » (heures sur deux chiffres au moins). */
export function clockLabel(seconds: number): string {
  const ms = Math.max(0, Math.round(seconds * 1000));
  const two = (v: number): string => String(v).padStart(2, "0");
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor(ms / 60_000) % 60;
  const s = Math.floor(ms / 1000) % 60;
  return `${two(h)}:${two(m)}:${two(s)}.${String(ms % 1000).padStart(3, "0")}`;
}
