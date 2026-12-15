// Image courante d'une vue (Syntaxe, Données) lue par `frames_window` (une image) : son rang de
// décodage, ou la raison de son absence. Règle commune (revue finale V-I3, V-I4) : l'image est
// cherchée par son rang de présentation dans la réponse (jamais `items[0]` pris pour elle) ; absente,
// elle n'est « pas encore indexée » et la fenêtre est relue quand les images publiées de la piste
// avancent ; si l'indexation s'est arrêtée avant elle (annulée ou en échec), elle ne le sera jamais
// et la vue le dit.
import type { FrameItem, FramesWindow, SessionId } from "@contract";
import { useState } from "react";
import { publishedOf } from "../store/app";
import { useApp } from "../store/context";
import { type QueryState, useEngineQuery, valueOf } from "./useEngineQuery";

export interface FrameItemState {
  item: FrameItem | null;
  query: QueryState<FramesWindow>;
  /**
   * Image absente de l'index : `waiting` (l'indexation ne l'a pas encore atteinte), `interrupted`
   * (l'indexation s'est arrêtée avant elle) ; `null` sinon.
   */
  missing: "waiting" | "interrupted" | null;
}

export function useFrameItem(
  base: { session: SessionId; video: number } | null,
  presIdx: number | null,
  attempt = 0,
): FrameItemState {
  const publishedList = useApp((s) => s.published);
  const published = publishedOf(publishedList, base?.video ?? null);
  const index = useApp((s) => s.index);
  const jobs = useApp((s) => s.jobs);
  // Image courante trouvée absente de la fenêtre (clé session:piste:image), en attente de l'index.
  const [waiting, setWaiting] = useState<string | null>(null);
  const imageKey = base !== null && presIdx !== null ? `${base.session}:${base.video}:${presIdx}` : null;
  const waitIndex = imageKey !== null && waiting === imageKey;
  const query = useEngineQuery(
    "frames_window",
    base !== null && presIdx !== null ? { ...base, mode: "all", pres_idx: presIdx, count: 1 } : null,
    { attempt, version: waitIndex ? String(published ?? "") : "" },
  );
  const item = valueOf(query)?.items.find((i) => i.pres_idx === presIdx) ?? null;
  // Fenêtre lue sans l'image courante : pas encore indexée (dit, jamais « en cours »), aussi pendant
  // la relecture qui suit l'avancée de l'index (état ajusté pendant le rendu).
  if (query.status === "ready" && (item === null) !== waitIndex) setWaiting(item === null ? imageKey : null);
  const notIndexed = (query.status === "ready" && item === null) || (waitIndex && query.status === "loading");
  const indexFailed = Object.values(jobs).some(
    (j) => base !== null && j.session === base.session && j.kind === "index" && j.state === "failed",
  );
  const stopped = index !== null && !index.complete && (index.cancelled || indexFailed);
  return { item, query, missing: notIndexed ? (stopped ? "interrupted" : "waiting") : null };
}
