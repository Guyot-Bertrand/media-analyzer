// Présentation des indicateurs TR 101 290 de la vue Transport : nom normatif (jamais traduit,
// infobulle `term-<nom>` traduite), LED et libellé de l'état rendu par le moteur
// (`IndicatorView.state`), écriture d'un instant d'arrivée. Aucun état n'est déduit ici.
import type { IndicatorStateName, StructureNode, TrIndicatorCode } from "@contract";
import type { LedState } from "../Led/Led";

/** Nom normatif de chaque indicateur (ETSI TR 101 290 §5.2), affiché tel quel. */
export const INDICATOR_NAMES: Record<TrIndicatorCode, string> = {
  "1.1": "TS_sync_loss",
  "1.2": "Sync_byte_error",
  "1.3": "PAT_error",
  "1.4": "Continuity_count_error",
  "1.5": "PMT_error",
  "1.6": "PID_error",
  "2.1": "Transport_error",
  "2.2": "CRC_error",
  "2.3a": "PCR_repetition_error",
  "2.3b": "PCR_discontinuity_indicator_error",
  "2.4": "PCR_accuracy_error",
  "2.5": "PTS_error",
  "2.6": "CAT_error",
};

/** LED de l'état d'un indicateur ; `null` : sans objet pour les PID demandés. */
export function stateLed(state: IndicatorStateName | null): LedState {
  switch (state) {
    case "pending":
      return "run";
    case "correct":
      return "ok";
    case "not_evaluable":
      return "info";
    case "warning":
      return "warn";
    case "error":
      return "err";
    case "disabled":
    case null:
      return "off";
  }
}

/** Identifiant Fluent du libellé de l'état d'un indicateur. */
export function stateLabelId(state: IndicatorStateName | null): string {
  return state === null ? "tr-ind-none" : `tr-ind-${state.replace("_", "-")}`;
}

/** Ticks de l'horloge d'arrivée par seconde (27 MHz, comme le PCR). */
const TICKS_PER_SECOND = 27_000_000;

/** Instant d'arrivée (ticks de 27 MHz) écrit « hh:mm:ss.mmm ». */
export function formatArrival(ticks: number): string {
  const ms = Math.floor(ticks / (TICKS_PER_SECOND / 1000));
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor(ms / 60_000) % 60;
  const s = Math.floor(ms / 1000) % 60;
  const pad = (v: number, n = 2): string => String(v).padStart(n, "0");
  return `${pad(h)}:${pad(m)}:${pad(s)}.${pad(ms % 1000, 3)}`;
}

/**
 * PID cités par l'arbre de structure rendu par le moteur (PMT des programmes et flux), pour le
 * filtre, et PID du PCR des programmes, triés ; aucune règle.
 */
export function pidsOf(root: StructureNode | null): { pids: number[]; pcrPids: number[] } {
  const all = new Set<number>();
  const pcr = new Set<number>();
  const visit = (node: StructureNode): void => {
    const k = node.kind;
    if (k.type === "program") {
      all.add(k.pmt_pid);
      if (k.pcr_pid !== null) pcr.add(k.pcr_pid);
    } else if (k.type === "stream") {
      all.add(k.pid);
    }
    for (const child of node.children) visit(child);
  };
  if (root !== null) visit(root);
  const sorted = (s: Set<number>): number[] => [...s].sort((a, b) => a - b);
  return { pids: sorted(all), pcrPids: sorted(pcr) };
}
