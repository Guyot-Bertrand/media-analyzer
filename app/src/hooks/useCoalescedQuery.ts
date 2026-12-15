// Lecture relue quand une version voulue avance (par exemple à chaque événement de progression
// d'une analyse), sans jamais abandonner la lecture en vol : elle finit, puis la donnée est relue
// une fois si la version voulue a changé entre-temps. Une autre requête (autre session, autre
// filtre), elle, abandonne la lecture de l'ancienne et repart de la version voulue.
import { useState } from "react";
import type { Req, ReplyMethod, ReplyValue } from "../api/types";
import { useEngineQuery, type QueryState } from "./useEngineQuery";

export function useCoalescedQuery<M extends ReplyMethod>(
  method: M,
  request: Req<M> | null,
  wanted: string,
  attempt = 0,
): QueryState<ReplyValue<M>> {
  const owner = request === null ? null : JSON.stringify(request);
  const [stored, setAsked] = useState<{ owner: string | null; version: string }>({ owner, version: wanted });
  const asked = stored.owner === owner ? stored : { owner, version: wanted };
  if (asked !== stored) setAsked(asked);
  const state = useEngineQuery(method, request, { version: asked.version, attempt });
  // Lecture réglée (prête ou en échec) : la version voulue est demandée (état ajusté pendant le
  // rendu, d'après le rendu précédent).
  if (state.status !== "loading" && asked === stored && asked.version !== wanted) {
    setAsked({ owner, version: wanted });
  }
  return state;
}
