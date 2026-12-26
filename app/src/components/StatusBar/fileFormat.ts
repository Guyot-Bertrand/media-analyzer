// Format du fichier ouvert, pour la barre d'état (StatusBar.dc.html) : conteneur, taille des paquets
// et nombre de programmes d'un TS ; format seul d'un ES brut. Ce que le moteur rend : la racine du
// fichier (`FileInfo::root`) et les programmes de son arbre de structure (nœuds `program`), jamais
// déduits ; tant que l'arbre n'est pas lu, le nombre de programmes n'est pas dit. L'origine de l'heure
// d'arrivée d'un TS (`arrival`, RPT.ARRIVAL.01) est celle que dit le moteur. Un MP4 : sa forme
// décidée par le moteur (MP4, MOV, fMP4, fragment fMP4 seul). Un MPD : son type et ses Period.
import type {
  ArrivalSource,
  BmffKindName,
  RootInfo,
  StructureNode,
} from "@contract";
import { CODEC_SHORT_NAMES } from "../DataPanel/labels";

export type FileFormat =
  | {
      type: "ts";
      packetSize: number;
      programs: number | null;
      arrival: ArrivalSource;
    }
  | { type: "es"; codec: string }
  | { type: "mp4"; kind: BmffKindName }
  | { type: "dash"; live: boolean; periods: number | null }
  | null;

/** Programmes de l'arbre (nœuds `program`, à toute profondeur). */
function programsOf(node: StructureNode): number {
  return (
    (node.kind.type === "program" ? 1 : 0) +
    node.children.reduce((n, c) => n + programsOf(c), 0)
  );
}

export function fileFormat(
  root: RootInfo,
  tree: StructureNode | null,
): FileFormat {
  // MPD (M8d) : `MPD@type` et nombre de Period, dits par la racine de l'arbre.
  if (tree?.kind.type === "manifest" && tree.kind.format === "dash")
    return { type: "dash", live: tree.kind.live, periods: tree.kind.periods ?? null };
  switch (root.type) {
    case "transport_stream":
      return {
        type: "ts",
        packetSize: root.packet_size,
        programs: tree === null ? null : programsOf(tree),
        arrival: root.arrival,
      };
    case "raw_es":
      return { type: "es", codec: CODEC_SHORT_NAMES[root.codec] };
    case "bmff":
      return { type: "mp4", kind: root.kind };
    default:
      return null;
  }
}
