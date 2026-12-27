// LED des onglets Syntaxe et Transport de la session prête (voir `tabLed`) : état de la dernière
// analyse de chaque genre lu par `analyses` et compteurs du rapport de chaque famille lus par
// `report_counts` (Syntaxe : `syntax` et `video`, sa fiche ; Transport : `tr101290` et `transport`).
//
// Relectures (jamais à chaque image) : `analyses` selon `useAnalyses` ; les compteurs quand le moteur
// annonce que ceux du rapport ont changé (`report_counts`), sans abandonner la lecture en vol.
import type { AnalysisKind, Event, FamilyName, RunState, SessionId } from "@contract";
import { useAnalyses } from "../../hooks/useAnalyses";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import type { LedState } from "../Led/Led";
import { allJudged } from "../VideoSheet/check";
import { tabLed, type LedTab } from "./tabLed";

/** Genre d'analyse et familles du rapport de chaque onglet. */
const SOURCES: Record<LedTab, { kind: AnalysisKind; families: FamilyName[] }> = {
  syntax: { kind: "syntax", families: ["syntax", "video"] },
  transport: { kind: "tr101290", families: ["tr101290", "transport"] },
};

/** Compteurs de la famille de l'onglet, relus quand ceux du rapport changent. */
function useFamilyCounts(session: SessionId | null, families: FamilyName[]): { errors: number; warnings: number } | null {
  const q = useEngineQuery("report_counts", session === null ? null : { session, filter: { families } }, {
    refreshOn: (e: Event) => (e.type === "report_counts" && e.session === session) || e.type === "resync",
  });
  return valueOf(q);
}

/** LED de chaque onglet qui en porte une ; vide sans session prête. */
export function useTabLeds(session: SessionId | null): Partial<Record<LedTab, LedState>> {
  const analyses = useAnalyses(session);
  const syntax = useFamilyCounts(session, SOURCES.syntax.families);
  const transport = useFamilyCounts(session, SOURCES.transport.families);
  if (session === null) return {};
  /** Dernière analyse du genre ; `null` : jamais lancée, ou pas encore lu. */
  const run = (tab: LedTab): RunState | null => analyses?.analyses.find((a) => a.kind === SOURCES[tab].kind)?.current?.state ?? null;
  return {
    syntax: tabLed("syntax", run("syntax"), syntax, allJudged(analyses?.videos)),
    transport: tabLed("transport", run("transport"), transport),
  };
}
