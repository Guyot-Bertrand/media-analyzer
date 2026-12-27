// LED des onglets Syntaxe et Transport de la session prête (voir `tabLed`) : état de la dernière
// analyse de chaque genre lu par `analyses` et compteurs du rapport de chaque famille lus par
// `report_counts` (Syntaxe : `syntax` et `video`, sa fiche ; Transport : `tr101290` et `transport`).
//
// Relectures (jamais à chaque image) : `analyses` quand l'état d'une tâche de la session change
// (pas son avancement) et après une relecture de l'état (`resync`) ; les compteurs quand le moteur
// annonce que ceux du rapport ont changé (`report_counts`), sans abandonner la lecture en vol.
import type { AnalysisKind, Event, FamilyName, RunState, SessionId } from "@contract";
import { useEffect, useState } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useApp, useClient } from "../../store/context";
import type { LedState } from "../Led/Led";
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

/** État de la dernière analyse de chaque genre (`null` : jamais lancée, ou pas encore lu). */
function useRunStates(session: SessionId | null): Partial<Record<AnalysisKind, RunState>> | null {
  const client = useClient();
  // États des tâches de la session (pas leur avancement) : la clé ne change qu'à une transition.
  const jobStates = useApp((s) =>
    Object.values(s.jobs)
      .map((j) => `${j.job}:${j.state}`)
      .join(","),
  );
  const [resyncs, setResyncs] = useState(0);
  useEffect(
    () =>
      client.onEvent((e) => {
        if (e.type === "resync") setResyncs((n) => n + 1);
      }),
    [client],
  );
  const key = `${session ?? ""}|${jobStates}|${resyncs}`;
  const [read, setRead] = useState<{ key: string; session: SessionId; states: Partial<Record<AnalysisKind, RunState>> | null } | null>(null);
  useEffect(() => {
    if (session === null) return undefined;
    let live = true;
    client.answer("analyses", { session }).then(
      (v) => {
        const states: Partial<Record<AnalysisKind, RunState>> = {};
        for (const a of v.analyses) if (a.current !== null) states[a.kind] = a.current.state;
        if (live) setRead({ key, session, states });
      },
      // Lecture en échec : aucun état connu (LED inactive), relue à la transition suivante.
      () => {
        if (live) setRead({ key, session, states: null });
      },
    );
    return () => {
      live = false;
    };
  }, [client, session, key]);
  // Pendant une relecture, la dernière lecture de la même session reste montrée.
  return read !== null && read.session === session ? read.states : null;
}

/** LED de chaque onglet qui en porte une ; vide sans session prête. */
export function useTabLeds(session: SessionId | null): Partial<Record<LedTab, LedState>> {
  const runs = useRunStates(session);
  const syntax = useFamilyCounts(session, SOURCES.syntax.families);
  const transport = useFamilyCounts(session, SOURCES.transport.families);
  if (session === null) return {};
  return {
    syntax: tabLed("syntax", runs?.[SOURCES.syntax.kind] ?? null, syntax),
    transport: tabLed("transport", runs?.[SOURCES.transport.kind] ?? null, transport),
  };
}
