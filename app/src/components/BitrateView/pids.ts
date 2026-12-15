// Nature et couleur des PID de la vue Débits, tirées de l'arbre de structure rendu par le moteur
// (aucune règle d'analyse) : libellé de la ligne de l'arbre qui porte le PID (flux, PMT d'un
// programme, table PSI/SI, PCR dédié) ; le PID nul (ISO/IEC 13818-1 §2.4.3.3) est le bourrage ;
// un PID que l'arbre ne cite pas est dit tel. Couleurs de la maquette : flux élémentaires sur
// `--series-1…4` dans l'ordre des PID (reprises au-delà), tables et PID non cités sur
// `--series-5`, bourrage sur `--series-6`.
import type { StructureNode } from "@contract";
import type { useT } from "../../i18n/I18nProvider";
import { rawLabel, rowLabel } from "../StructureTree/StructureTree";
import { NULL_PID, treeRows } from "../StructureTree/tree";

type T = ReturnType<typeof useT>;

export interface PidInfo {
  /** Nature du PID (colonne « Type », infobulle de la légende). */
  label: string;
  /** Libellé non traduisible (nom normatif d'une table, `translate="no"`). */
  raw?: boolean;
  /** Couleur : rang dans `--series-1…6`. */
  slot: number;
}

/** Couleurs des flux élémentaires (`--series-1…4`), des tables (`5`) et du bourrage (`6`). */
const STREAM_SLOTS = 4;
const TABLE_SLOT = 5;
const NULL_SLOT = 6;

/** Nature et couleur de chaque PID de `pids` (croissants, tels que rendus par le moteur). */
export function pidInfos(root: StructureNode | null, pids: readonly number[], t: T): Map<number, PidInfo> {
  const named = new Map<number, { stream: boolean; label: string; raw: boolean }>();
  if (root !== null) {
    for (const row of treeRows(root, new Set())) {
      if (row.pid === null || named.has(row.pid)) continue;
      const k = row.node?.kind;
      if (k?.type === "stream") named.set(row.pid, { stream: true, label: rowLabel(row, t, null), raw: false });
      else if (k?.type === "program") {
        named.set(row.pid, { stream: false, label: t("br-type-pmt", { program: k.program }), raw: false });
      } else named.set(row.pid, { stream: false, label: rowLabel(row, t, null), raw: rawLabel(row) });
    }
  }
  const out = new Map<number, PidInfo>();
  let streams = 0;
  for (const pid of pids) {
    const n = named.get(pid);
    if (pid === NULL_PID && n === undefined) {
      out.set(pid, { label: t("br-type-null"), slot: NULL_SLOT });
    } else if (n === undefined) {
      out.set(pid, { label: t("br-type-other"), slot: TABLE_SLOT });
    } else if (n.stream) {
      out.set(pid, { label: n.label, slot: (streams % STREAM_SLOTS) + 1 });
      streams += 1;
    } else {
      out.set(pid, { label: n.label, raw: n.raw, slot: TABLE_SLOT });
    }
  }
  return out;
}
