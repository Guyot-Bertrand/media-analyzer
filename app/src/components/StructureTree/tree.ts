// Lignes de l'arbre de structure (StructureTree.dc.html), tirées de la réponse `structure` du
// moteur sans rien recalculer : ordre et rangement des nœuds du moteur (un PID hors programme reste
// où le moteur le met), état agrégé du moteur. Seul ajout : la ligne du PID porteur du PCR d'un
// programme quand ce PID n'est pas un de ses flux (PCR sur PID dédié, STRUCT.TREE.02) ; elle n'a
// pas d'état propre (ses messages comptent dans celui du programme).
import type { NodeState, StructureNode } from "@contract";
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
} as const;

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
    case "transport_stream":
    case "other":
    case "manifest":
      return "ts";
    case "variant":
      return "video";
    case "rendition":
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
 * replié (`collapsed`) sont omis.
 */
export function treeRows(root: StructureNode, collapsed: ReadonlySet<string>): TreeRow[] {
  const rows: TreeRow[] = [];
  const streams = streamPrograms(root);
  const visit = (node: StructureNode, depth: number, parent: string | null): void => {
    const k = node.kind;
    const place = pcrPlace(node, streams);
    const pcrPid = place?.type === "dedicated" ? place.pid : null;
    const hasChildren = node.children.length > 0 || pcrPid !== null;
    const expanded = hasChildren && !collapsed.has(node.id);
    let stream: TreeRow["stream"] = null;
    // Piste vidéo du moteur seulement pour un flux qu'il dit indexé.
    if (k.type === "stream") stream = { pid: k.pid, video: k.analysis === "indexed" ? k.video : null };
    else if (k.type === "raw_es") stream = { pid: null, video: k.video };
    rows.push({
      id: node.id,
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
    });
    if (!expanded) return;
    for (const child of node.children) visit(child, depth + 1, node.id);
    if (pcrPid !== null) {
      rows.push({
        id: `${node.id}/pcr`,
        depth: depth + 1,
        parent: node.id,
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
      });
    }
  };
  visit(root, 0, null);
  return rows;
}

/** Programmes, flux élémentaires et tables PSI/SI de l'arbre (pied du panneau). */
export function treeCounts(root: StructureNode): { programs: number; streams: number; tables: number } {
  const out = { programs: 0, streams: 0, tables: 0 };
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

/** LED d'une ligne : toujours l'état agrégé du moteur ; aucune pour la ligne d'un PCR dédié. */
export function rowLed(row: TreeRow): LedState | null {
  return row.node === null ? null : LED_OF_STATE[row.node.state];
}

/** Flux de l'arbre pour le rail replié (STRUCT.TREE.08) : toutes les lignes de flux, repliées ou non. */
export function streamRows(root: StructureNode): TreeRow[] {
  return treeRows(root, new Set()).filter((r) => r.stream !== null);
}
