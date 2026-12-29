// LED des onglets Syntaxe, Transport et Timing de la session prête (voir `tabLed`) : état de la dernière
// analyse de chaque genre lu par `analyses` et compteurs du rapport lus par `report_counts` (Syntaxe : `syntax`
// et la conformité vidéo, sa fiche ; Transport : `tr101290` et `transport`).
//
// Timing : ce que dit `timing_view` de la vidéo choisie, comme son panneau Défauts ; une autre vidéo n'accuse pas
// celle-ci. Cette lecture lance l'analyse qui attend l'ouverture de l'onglet : elle n'est faite que si celle de cette
// vidéo est déjà demandée (`Analyses::timings`).
//
// Relectures (jamais à chaque image) : `analyses` selon `useAnalyses` ; les compteurs quand le moteur
// annonce que ceux du rapport ont changé (`report_counts`), sans abandonner la lecture en vol.
import type { AnalysisKind, Event, ReportFilter, RunState, SessionId } from "@contract";
import { useAnalyses } from "../../hooks/useAnalyses";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useApp } from "../../store/context";
import type { LedState } from "../Led/Led";
import { useTimingView } from "../TimingView/useTiming";
import { timingLed } from "../TimingView/verdict";
import { allJudged } from "../VideoSheet/check";
import { tabLed, type LedTab } from "./tabLed";

/** Messages du rapport comptés par la LED de chaque onglet. */
const COUNTED: Record<Exclude<LedTab, "timing">, ReportFilter> = {
  // Toutes les sous-familles sauf `timing` et `buffer` : le filtre ne sait pas exclure.
  syntax: {
    families: ["syntax", "video"],
    sub_families: ["h264", "hevc", "mpeg2", "order", "profile", "level", "output", "systems", "dvb", "hdr", "index", "mp4", "pass"],
  },
  transport: { families: ["tr101290", "transport"] },
};

/** Compteurs d'un onglet, relus quand ceux du rapport changent. */
function useCounts(session: SessionId | null, filter: ReportFilter): { errors: number; warnings: number } | null {
  const q = useEngineQuery("report_counts", session === null ? null : { session, filter }, {
    refreshOn: (e: Event) => (e.type === "report_counts" && e.session === session) || e.type === "resync",
  });
  return valueOf(q);
}

/** LED de chaque onglet qui en porte une ; vide sans session prête. */
export function useTabLeds(session: SessionId | null): Partial<Record<LedTab, LedState>> {
  const analyses = useAnalyses(session);
  const syntax = useCounts(session, COUNTED.syntax);
  const transport = useCounts(session, COUNTED.transport);
  const video = useApp((s) => s.selection.video);
  const launched = analyses?.timings?.some((x) => x.video === video) === true;
  const { view: timing } = useTimingView(session, launched ? video : null, { progress: false });
  /** Dernière analyse du genre ; `null` : jamais lancée, ou pas encore lu. */
  const run = (kind: AnalysisKind): RunState | null => analyses?.analyses.find((a) => a.kind === kind)?.current?.state ?? null;
  if (session === null) return {};
  return {
    syntax: tabLed("syntax", run("syntax"), syntax, allJudged(analyses?.videos)),
    transport: tabLed("transport", run("tr101290"), transport),
    timing: launched && timing !== null ? timingLed(timing) : "off",
  };
}
