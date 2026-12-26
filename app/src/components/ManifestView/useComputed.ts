// Segments calculés de la Representation choisie (DASH.SEG.02), lus par pages de `MAX_COMPUTED_PAGE`
// rangs : la première aussitôt, les suivantes à la demande. Une page demandée pour une autre
// Representation (ou une autre session) est abandonnée, et n'est jamais montrée sous celle-ci.
import { MAX_COMPUTED_PAGE, type SessionId } from "@contract";
import { useEffect, useRef, useState } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { useClient } from "../../store/context";
import type { Failure } from "../EmptyState/EmptyState";
import type { Computed } from "./mpd";

interface State {
  owner: string | null;
  value: Computed | null;
  error: Failure | null;
}

export interface ComputedSegments {
  /** `null` : rien de lu, ou rien à calculer. */
  value: Computed | null;
  error: Failure | null;
  /** Lit la page suivante, ou relit celle qui a échoué ; sans effet pendant une lecture. */
  more: () => void;
}

/** `variant` : rang de la variante, `null` : aucune Representation à calculer. */
export function useComputed(session: SessionId | null, variant: number | null): ComputedSegments {
  const client = useClient();
  const owner = session === null || variant === null ? null : `${session}|${variant}`;
  const [state, setState] = useState<State>({ owner, value: null, error: null });
  if (state.owner !== owner) setState({ owner, value: null, error: null });
  const own: State = state.owner === owner ? state : { owner, value: null, error: null };
  const flying = useRef<AbortController | null>(null);

  const read = (from: number): void => {
    if (session === null || variant === null || flying.current !== null) return;
    const ctrl = new AbortController();
    flying.current = ctrl;
    client.query("computed_segments", { session, variant, from, count: MAX_COMPUTED_PAGE }, { signal: ctrl.signal }).then(
      (page) => {
        if (ctrl.signal.aborted) return;
        flying.current = null;
        setState((s) => {
          if (s.owner !== owner) return s;
          const rows = from === 0 ? page.rows : [...(s.value?.rows ?? []), ...page.rows];
          return { owner, value: { anchor: page.anchor_line, total: page.total, capped: page.capped, rows, next: from + MAX_COMPUTED_PAGE }, error: null };
        });
      },
      (e: unknown) => {
        if (ctrl.signal.aborted) return;
        flying.current = null;
        if (!isAbort(e)) setState((s) => (s.owner === owner ? { ...s, error: asFailure(e) } : s));
      },
    );
  };

  const first = useRef(read);
  useEffect(() => {
    first.current = read;
  });
  useEffect(() => {
    if (owner === null) return;
    first.current(0);
    return () => {
      flying.current?.abort();
      flying.current = null;
    };
  }, [owner]);

  const value = own.value;
  // Aucun segment, ou aucun dont l'URL soit calculable : rien à montrer.
  const empty = value === null || (value.rows.length === 0 && value.next >= value.total);
  return { value: empty ? null : value, error: own.error, more: () => read(value?.next ?? 0) };
}
