// LED des onglets Syntaxe, Transport et Timing de la session prête (voir `tabLed`) : état de la dernière
// analyse de chaque genre lu par `analyses` et compteurs du rapport lus par `report_counts` (Syntaxe : `syntax`
// et la conformité vidéo, sa fiche ; Timing : les sous-familles `timing` et `buffer` de `video` ; Transport :
// `tr101290` et `transport`).
//
// `timing_view` lance l'analyse qui attend l'ouverture de l'onglet : elle n'est lue ici que si le timing et les
// buffers sont finis, seul cas où la LED peut être verte.
//
// Relectures (jamais à chaque image) : `analyses` selon `useAnalyses` ; les compteurs quand le moteur
// annonce que ceux du rapport ont changé (`report_counts`), sans abandonner la lecture en vol.
import type { AnalysisKind, Event, ReportFilter, RunState, SessionId } from "@contract";
import { useAnalyses } from "../../hooks/useAnalyses";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useApp } from "../../store/context";
import type { LedState } from "../Led/Led";
import { allJudged } from "../VideoSheet/check";
import { tabLed, type LedTab } from "./tabLed";

/** Messages du rapport comptés par la LED de chaque onglet. */
const COUNTED: Record<LedTab, ReportFilter> = {
  // Toutes les sous-familles sauf `timing` et `buffer` : le filtre ne sait pas exclure.
  syntax: {
    families: ["syntax", "video"],
    sub_families: ["h264", "hevc", "mpeg2", "order", "profile", "level", "output", "systems", "dvb", "hdr", "index", "mp4", "pass"],
  },
  transport: { families: ["tr101290", "transport"] },
  timing: { families: ["video"], sub_families: ["timing", "buffer"] },
};

/** Compteurs d'un onglet, relus quand ceux du rapport changent. */
function useCounts(session: SessionId | null, filter: ReportFilter): { errors: number; warnings: number } | null {
  const q = useEngineQuery("report_counts", session === null ? null : { session, filter }, {
    refreshOn: (e: Event) => (e.type === "report_counts" && e.session === session) || e.type === "resync",
  });
  return valueOf(q);
}

/** Timing et buffers finis et jugés en entier. Plusieurs vidéos : faux, une seule est lue. */
function useTimingJudged(session: SessionId | null, done: boolean): boolean {
  const videos = useApp((s) => s.session?.file?.videos);
  const only = videos?.length === 1 ? (videos[0]?.video ?? null) : null;
  const q = useEngineQuery("timing_view", session !== null && done && only !== null ? { session, video: only } : null, {
    refreshOn: (e: Event) => (e.type === "report_counts" && e.session === session) || e.type === "resync",
  });
  const view = valueOf(q);
  return q.status === "ready" && view?.verdict === "ok" && view.buffers.type === "done" && !view.stale;
}

/** LED de chaque onglet qui en porte une ; vide sans session prête. */
export function useTabLeds(session: SessionId | null): Partial<Record<LedTab, LedState>> {
  const analyses = useAnalyses(session);
  const syntax = useCounts(session, COUNTED.syntax);
  const transport = useCounts(session, COUNTED.transport);
  const timing = useCounts(session, COUNTED.timing);
  /** Dernière analyse du genre ; `null` : jamais lancée, ou pas encore lu. */
  const run = (kind: AnalysisKind): RunState | null => analyses?.analyses.find((a) => a.kind === kind)?.current?.state ?? null;
  const [drift, buffers] = [run("timing"), run("buffers")];
  const judged = useTimingJudged(session, drift === "complete" && buffers === "complete");
  if (session === null) return {};
  return {
    syntax: tabLed("syntax", run("syntax"), syntax, allJudged(analyses?.videos)),
    transport: tabLed("transport", run("tr101290"), transport),
    timing: tabLed("timing", drift === "complete" && buffers === "running" ? "running" : drift, timing, judged),
  };
}
