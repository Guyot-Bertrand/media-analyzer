// Arbre de structure de la session prête : `structure` relue quand ce qu'elle reflète change — la
// génération de la structure (égalité seulement : elle boucle modulo 2^32), les compteurs du
// rapport (l'état agrégé des nœuds compte les messages), la fin de l'indexation (un nœud reste
// « en attente » tant qu'elle n'est pas finie) et la fin d'une tâche d'analyse (états des
// indicateurs). Une seule lecture pour la coque, l'arbre et son rail.
import type { Structure } from "@contract";
import { useState } from "react";
import { useEngineQuery, type QueryState } from "../../hooks/useEngineQuery";
import { useApp } from "../../store/context";

export interface StructureQuery {
  state: QueryState<Structure>;
  /** Relance la lecture après un échec. */
  retry: () => void;
}

export function useStructure(): StructureQuery {
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const generation = useApp((s) => s.generation);
  const counts = useApp((s) => s.reportCounts);
  const indexed = useApp((s) => s.index?.complete === true);
  const finished = useApp(
    (s) => Object.values(s.jobs).filter((j) => j.state === "done" && j.kind !== "index").length,
  );
  const [attempt, setAttempt] = useState(0);
  const version = [
    generation ?? "",
    counts === null ? "" : `${counts.errors}/${counts.warnings}/${counts.infos}/${counts.runs.join(",")}`,
    indexed ? 1 : 0,
    finished,
  ].join(":");
  const state = useEngineQuery("structure", ready && sessionId !== null ? { session: sessionId } : null, {
    version,
    attempt,
  });
  return { state, retry: () => setAttempt((a) => a + 1) };
}
