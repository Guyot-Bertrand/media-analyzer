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
}

/**
 * Flux non analysé (STRUCT.TREE.04) : vidéo sans piste indexée, audio sans codec découpé (codec
 * inconnu, ou AC-4, reconnu dans la PMT seulement), sous-titres, télétexte, SCTE-35, données.
 */
export function isNotAnalysed(node: StructureNode): boolean {
  const k = node.kind;
  if (k.type !== "stream") return false;
  switch (k.kind.type) {
    case "video":
      return k.video === null;
    case "audio":
      return k.kind.codec === null || k.kind.codec === "ac4";
    default:
      return true;
  }
}

function iconOf(node: StructureNode): TreeIcon {
  const k = node.kind;
  switch (k.type) {
    case "transport_stream":
    case "other":
      return "ts";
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

/** PID porteur du PCR d'un programme quand aucun de ses flux ne le porte (PID dédié). */
export function dedicatedPcr(program: StructureNode): number | null {
  const k = program.kind;
  if (k.type !== "program" || k.pcr_pid === null || k.pcr_pid === NULL_PID) return null;
  const pcr = k.pcr_pid;
  const onStream = program.children.some((c) => c.kind.type === "stream" && c.kind.pid === pcr);
  return onStream ? null : pcr;
}

/**
 * Lignes visibles de l'arbre, parent avant enfants, dans l'ordre du moteur ; les enfants d'un nœud
 * replié (`collapsed`) sont omis.
 */
export function treeRows(root: StructureNode, collapsed: ReadonlySet<string>): TreeRow[] {
  const rows: TreeRow[] = [];
  const visit = (node: StructureNode, depth: number, parent: string | null): void => {
    const k = node.kind;
    const pcrPid = dedicatedPcr(node);
    const hasChildren = node.children.length > 0 || pcrPid !== null;
    const expanded = hasChildren && !collapsed.has(node.id);
    let stream: TreeRow["stream"] = null;
    if (k.type === "stream") stream = { pid: k.pid, video: k.video };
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
      pcr: k.type === "stream" && k.carries_pcr,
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

/**
 * LED d'une ligne : l'état du moteur ; un flux non analysé sans message porte la LED éteinte (rien
 * n'y est vérifié en détail), mais un message ou un indicateur sur son PID reste montré.
 */
export function rowLed(row: TreeRow): LedState | null {
  const node = row.node;
  if (node === null) return null;
  if (row.notAnalysed && node.state !== "error" && node.state !== "warning") return "off";
  return LED_OF_STATE[node.state];
}

/** Flux de l'arbre pour le rail replié (STRUCT.TREE.08) : toutes les lignes de flux, repliées ou non. */
export function streamRows(root: StructureNode): TreeRow[] {
  return treeRows(root, new Set()).filter((r) => r.stream !== null);
}
