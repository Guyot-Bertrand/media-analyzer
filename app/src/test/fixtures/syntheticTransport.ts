// Données synthétiques des tests de la vue Transport et du bandeau des analyses : tableau de bord
// TR 101 290 (13 indicateurs), histogrammes et informations PCR, sur la session synthétique de
// `syntheticEngine`. Pas des données du corpus ni des maquettes.
import type {
  AnalysisRef,
  IndicatorStateName,
  IndicatorView,
  JobInfo,
  JobState,
  OccurrenceRef,
  PcrInfo,
  RunState,
  TrDashboard,
  TrHistogram,
  TrIndicatorCode,
} from "@contract";
import { SYNTHETIC_VIDEO } from "./syntheticEngine";

export const SYNTHETIC_CODES: readonly TrIndicatorCode[] = [
  "1.1",
  "1.2",
  "1.3",
  "1.4",
  "1.5",
  "1.6",
  "2.1",
  "2.2",
  "2.3a",
  "2.3b",
  "2.4",
  "2.5",
  "2.6",
];

/** Taille du fichier synthétique (octets). */
export const SYNTHETIC_TS_BYTES = 1_880_000;
/** Tâche de transport synthétique. */
export const SYNTHETIC_TR_JOB = 7;

/** Occurrence au paquet `packet`, située à l'image `pres` de la vidéo synthétique. */
export function syntheticOccurrence(packet: number, pres: number | null): OccurrenceRef {
  return {
    packet,
    offset: packet * 188,
    arrival: packet * 10_000,
    frame: pres === null ? null : { video: SYNTHETIC_VIDEO, decode_idx: pres, pres_idx: pres },
  };
}

export function syntheticAnalysis(state: RunState, bytesDone = SYNTHETIC_TS_BYTES): AnalysisRef {
  return {
    kind: "tr101290",
    run: 1,
    state,
    bytes_done: bytesDone,
    bytes_total: SYNTHETIC_TS_BYTES,
    job: SYNTHETIC_TR_JOB,
  };
}

/** Ligne d'un indicateur : `total` occurrences de `first` à `last` (paquets, images). */
export function syntheticIndicator(
  code: TrIndicatorCode,
  state: IndicatorStateName | null,
  occ: { total: number; first: [number, number | null]; last: [number, number | null] } | null = null,
): IndicatorView {
  return {
    indicator: code,
    priority: code.startsWith("1.") ? "p1" : "p2",
    state,
    total: occ?.total ?? 0,
    first: occ === null ? null : syntheticOccurrence(...occ.first),
    last: occ === null ? null : syntheticOccurrence(...occ.last),
  };
}

/**
 * Tableau de bord : 1.4 en erreur (3 occurrences, première à l'image 40, dernière sans image),
 * 2.4 en avertissement (1 occurrence), 1.6 pas encore évalué si l'analyse est en cours, les autres
 * corrects ; `state` de l'analyse reflétée.
 */
export function syntheticDashboard(state: RunState = "complete", bytesDone = SYNTHETIC_TS_BYTES): TrDashboard {
  const running = state === "running";
  const indicators = SYNTHETIC_CODES.map((code) => {
    if (code === "1.4") return syntheticIndicator(code, "error", { total: 3, first: [2000, 40], last: [9000, null] });
    if (code === "2.4") return syntheticIndicator(code, "warning", { total: 1, first: [5000, 100], last: [5000, 100] });
    if (code === "1.6" && running) return syntheticIndicator(code, "pending");
    if (code === "2.6") return syntheticIndicator(code, null);
    return syntheticIndicator(code, "correct");
  });
  return { analysis: syntheticAnalysis(state, bytesDone), states: [], summary: [], indicators };
}

/** Réponse sans analyse TR lancée. */
export function syntheticNoDashboard(): TrDashboard {
  return { analysis: null, states: [], summary: [], indicators: [] };
}

/** Histogramme de `indicator` : une occurrence dans la part `hit`. */
export function syntheticHistogram(indicator: TrIndicatorCode, points: number, hit = 2): TrHistogram {
  return {
    analysis: syntheticAnalysis("complete"),
    indicator,
    pid: null,
    pids: [],
    offset_from: 0,
    offset_to: SYNTHETIC_TS_BYTES,
    buckets: Array.from({ length: points }, (_, i) => (i === hit ? 1 : 0)),
  };
}

/** Informations PCR de `pid` : deux groupes. */
export function syntheticPcr(pid: number): PcrInfo {
  return {
    analysis: syntheticAnalysis("complete"),
    pid,
    rows: [
      { pid, slice: 0, mean_bps: 4_000_000, dev_min_ns: -120, dev_max_ns: 80, pcrs: 39 },
      { pid, slice: 10, mean_bps: 4_000_000, dev_min_ns: -593, dev_max_ns: 40, pcrs: 41 },
    ],
  };
}

/** Tâche de transport synthétique dans l'état `state`, à `progress`. */
export function syntheticTrJob(state: JobState, progress: number, session = 1): JobInfo {
  return {
    job: SYNTHETIC_TR_JOB,
    session,
    kind: "transport",
    priority: "background",
    state,
    progress,
    step: state === "running" ? "reading" : null,
    runs: [],
    error: null,
  };
}
