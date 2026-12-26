// Arbre de structure de la session prête : une lecture `structure` pour la coque, l'arbre et son
// rail, relue quand ce qu'elle reflète change :
// - la génération de la structure, comparée en égalité seulement (elle boucle modulo 2^32) à celle
//   de l'arbre affiché : un arbre déjà à la génération du store n'est pas relu (pas de seconde
//   lecture à l'ouverture, quand le store apprend la génération de sa propre lecture) ; l'état de
//   ces relectures est propre à la session ;
// - les compteurs du rapport (l'état agrégé des nœuds compte les messages), la fin de
//   l'indexation (un nœud reste « en attente » avant), la fin d'une tâche d'analyse (états des
//   indicateurs) ;
// - une relecture de l'état après reconnexion (`resync`).
// Une lecture en vol n'est jamais abandonnée pour un de ces changements : elle finit, puis l'arbre
// est relu une fois si la version voulue a changé entre-temps. Un changement de session, lui,
// abandonne la lecture de l'ancienne ; d'une analyse, d'une annulation ou d'un retour à la session qui
// les suit, le dernier arbre du même manifeste reste montré (`previous`, `held`), session d'avant close
// (`closed`) ou nouvelle déjà prête comprises, jusqu'à ce que la nouvelle rende le sien : ni l'arbre ni
// la barre d'onglets ne disparaissent.
import type { Structure } from "@contract";
import { useState } from "react";
import { useEngineQuery, type QueryState } from "../../hooks/useEngineQuery";
import { analysisPending, manifestSession } from "../../store/app";
import { useApp } from "../../store/context";

export interface StructureQuery {
  state: QueryState<Structure>;
  /** L'arbre montré est celui d'une session précédente du même manifeste. */
  held: boolean;
  /** Relance la lecture après un échec. */
  retry: () => void;
}

/**
 * Version demandée, propre à la session qui l'a vue (`session`) : compteurs, index et tâches
 * (`base`), génération d'arbre périmé déjà relue (`seen`) et nombre de ces relectures (`tick`).
 */
interface Wanted {
  session: number | null;
  base: string;
  seen: number | null;
  tick: number;
}

export function useStructure(): StructureQuery {
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  // Session d'une variante qui attend sa reconstitution : le moteur sert l'arbre du manifeste.
  const pending = useApp(analysisPending);
  const waiting = useApp((s) => analysisPending(s) && s.session?.state === "opening");
  const origin = useApp(manifestSession);
  const generation = useApp((s) => s.generation);
  const counts = useApp((s) => s.reportCounts);
  const indexed = useApp((s) => s.index?.complete === true);
  const finished = useApp(
    (s) => Object.values(s.jobs).filter((j) => j.state === "done" && j.kind !== "index").length,
  );
  const [attempt, setAttempt] = useState(0);
  const base = [
    counts === null ? "" : `${counts.errors}/${counts.warnings}/${counts.infos}/${counts.runs.join(",")}`,
    indexed ? 1 : 0,
    finished,
  ].join(":");
  const [stored, setWanted] = useState<Wanted>({ session: sessionId, base, seen: null, tick: 0 });
  // Une autre session repart de zéro : rien de la précédente n'est gardé.
  const wanted: Wanted = stored.session === sessionId ? stored : { session: sessionId, base, seen: null, tick: 0 };
  if (wanted !== stored) setWanted(wanted);
  const state = useEngineQuery("structure", (ready || waiting) && sessionId !== null ? { session: sessionId } : null, {
    version: `${wanted.base}|${wanted.tick}|${ready ? 1 : 0}`,
    attempt,
    refreshOn: (e) => e.type === "resync",
  });

  // Arbre affiché (réponse, ou la précédente de la même session pendant une relecture).
  const shown = state.status === "ready" ? state.value : state.status === "idle" ? null : state.previous;
  const staleGeneration = generation !== null && shown !== null && shown.generation !== generation;
  // Lecture réglée : la version voulue avance (mise à jour pendant le rendu, d'après le rendu
  // précédent, comme le recommande React pour un état dérivé).
  // Un arbre périmé est relu une fois par génération affichée (jamais en boucle si le moteur la
  // rend encore).
  if (state.status !== "loading" && wanted === stored) {
    const relead = staleGeneration && shown.generation !== wanted.seen;
    if (base !== wanted.base || relead) {
      setWanted({
        session: sessionId,
        base,
        seen: relead ? shown.generation : wanted.seen,
        tick: relead ? wanted.tick + 1 : wanted.tick,
      });
    }
  }

  // Dernier arbre lu, avec son manifeste : il sert jusqu'à celui de la session suivante du même.
  const [last, setLast] = useState<{ origin: number; value: Structure } | null>(null);
  if (state.status === "ready" && origin !== null && (last?.origin !== origin || last.value !== state.value)) {
    setLast({ origin, value: state.value });
  }
  const retry = (): void => setAttempt((a) => a + 1);
  const noValue = state.status === "idle" || (state.status !== "ready" && state.previous === null);
  if (noValue && (pending || ready) && last !== null && last.origin === origin) {
    const previous = last.value;
    return { state: state.status === "error" ? { ...state, previous } : { status: "loading", previous }, held: true, retry };
  }
  return { state, held: false, retry };
}
