// Données synthétiques des tests de la vue Débits : débits par PID et série du graphe sur la
// session synthétique de `syntheticEngine` (PAT 0x0000, vidéo 0x0100, audio 0x0101, PMT 0x1000,
// bourrage 0x1FFF). Les parts sont choisies pour que leur somme ne soit pas un compte rond
// recalculable par l'interface. Pas des données du corpus ni des maquettes.
import type { AnalysisRef, BitrateSeries, BitrateStats, FrameRef, RunState, SeriesPointView } from "@contract";
import { SYNTHETIC_VIDEO } from "./syntheticEngine";
import { SYNTHETIC_TR_JOB, SYNTHETIC_TS_BYTES } from "./syntheticTransport";

/** PID de la série synthétique, croissants (comme le moteur les rend). */
export const SYNTHETIC_BR_PIDS = [0x0000, 0x0100, 0x0101, 0x1000, 0x1fff] as const;

/** Analyse de débits synthétique dans l'état `state`. */
export function syntheticBrAnalysis(state: RunState, bytesDone = SYNTHETIC_TS_BYTES): AnalysisRef {
  return {
    kind: "bitrate",
    run: 3,
    state,
    bytes_done: bytesDone,
    bytes_total: SYNTHETIC_TS_BYTES,
    job: SYNTHETIC_TR_JOB,
  };
}

/** Débits : parts et débits tels qu'un moteur les rendrait (aucune somme à refaire). */
export function syntheticStats(state: RunState = "complete"): BitrateStats {
  return {
    analysis: syntheticBrAnalysis(state),
    total_packets: 10_000,
    mux_bps: 6_000_000,
    pids: [
      { pid: 0x0000, packets: 100, share: 0.0123, mean_bps: 73_800, min_bps: 70_000, max_bps: 80_000 },
      { pid: 0x0100, packets: 7000, share: 0.6789, mean_bps: 4_073_400, min_bps: 3_500_000, max_bps: 4_600_000 },
      { pid: 0x0101, packets: 1000, share: 0.1, mean_bps: 600_000, min_bps: 590_000, max_bps: 610_000 },
      { pid: 0x1000, packets: 100, share: 0.0111, mean_bps: 66_600, min_bps: null, max_bps: null },
      { pid: 0x1fff, packets: 1800, share: 0.1977, mean_bps: 1_186_200, min_bps: 900_000, max_bps: 1_400_000 },
    ],
  };
}

/** Débits sans analyse lancée. */
export function syntheticNoStats(): BitrateStats {
  return { analysis: null, total_packets: 0, mux_bps: null, pids: [] };
}

/**
 * Point d'une série de tranches `[from, to)` : débit de chaque PID, total du multiplex, image
 * qui contient son premier paquet (`frame`, `null` : aucune ; `pending` : pas encore indexée).
 */
export function syntheticPoint(from: number, to: number, frame: FrameRef | null, pending = false): SeriesPointView {
  const bps = [10_000, 4_000_000 + from * 1000, 600_000, 10_000, 1_380_000];
  return {
    slice_from: from,
    slice_to: to,
    offset: from * 18_800,
    packet: from * 100,
    bps: SYNTHETIC_BR_PIDS.map((pid, k) => ({ pid, bps: bps[k] ?? 0 })),
    total_bps: 6_000_000,
    frame,
    frame_pending: pending,
  };
}

/** Image `pres` de la vidéo synthétique (décodage décalé de deux, comme avec des images B). */
export function syntheticFrame(pres: number): FrameRef {
  return { video: SYNTHETIC_VIDEO, decode_idx: pres + 2, pres_idx: pres };
}

/**
 * Série synthétique : `n` points d'une tranche chacun (tranches 20 à 20 + n), ou de `width`
 * tranches s'il est donné (série ramenée par le moteur) ; le point `k` situé à l'image `5 k`.
 */
export function syntheticSeries(n = 10, width = 1, state: RunState = "complete"): BitrateSeries {
  const points: SeriesPointView[] = [];
  for (let k = 0; k < n; k++) {
    const from = 20 + k * width;
    points.push(syntheticPoint(from, from + width, syntheticFrame(5 * k)));
  }
  return { analysis: syntheticBrAnalysis(state), points };
}

/**
 * Valeurs synthétiques des variables du thème lues par le graphe (`--series-1…6`, `--text`,
 * `--text-3`, `--line`), posées sur <html> par les tests : deux jeux, pour vérifier qu'un
 * changement de thème est relu. Pas les valeurs de `tokens.css`.
 */
export const SYNTHETIC_THEME_COLORS = [
  { "--series-1": "#101010", "--series-2": "#202020", "--series-3": "#303030", "--series-4": "#404040", "--series-5": "#505050", "--series-6": "#606060", "--text": "#707070", "--text-3": "#808080", "--line": "#909090" },
  { "--series-1": "#111111", "--series-2": "#222222", "--series-3": "#333333", "--series-4": "#444444", "--series-5": "#555555", "--series-6": "#666666", "--text": "#777777", "--text-3": "#888888", "--line": "#999999" },
] as const;
