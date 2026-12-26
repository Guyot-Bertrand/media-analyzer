// Segments calculés de la Representation choisie (DASH.SEG.02), lus par pages de `MAX_COMPUTED_PAGE`
// rangs : la première aussitôt, les suivantes à la demande. Une page demandée pour une autre
// Representation (ou une autre session) est abandonnée, et n'est jamais montrée sous celle-ci.
// Autre session du même MPD (analyse d'une Representation) : tout ce qui était lu est relu, et reste
// montré jusqu'à être remplacé d'un coup.
import { MAX_COMPUTED_PAGE, type ManifestRef, type SessionId } from "@contract";
import { useEffect, useRef, useState } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { useClient } from "../../store/context";
import type { Failure } from "../EmptyState/EmptyState";
import { playlistKey } from "./manifest";
import type { Computed } from "./mpd";

interface State {
  /** Representation d'un MPD, quelle que soit la session. */
  owner: string | null;
  session: SessionId | null;
  value: Computed | null;
  error: Failure | null;
}

export interface ComputedSegments {
  /** `null` : rien de lu, ou rien à calculer. */
  value: Computed | null;
  error: Failure | null;
  /** Lit la page suivante ; pendant une lecture, elle est lue à la suite. */
  more: () => void;
  /** Reprend la lecture qui a échoué. */
  retry: () => void;
}

/** `mpd` : le même d'une session à l'autre ; `rep` : variante ou rendu, `null` : rien à calculer. */
export function useComputed(session: SessionId | null, mpd: string, rep: ManifestRef | null): ComputedSegments {
  const client = useClient();
  const owner = session === null || rep === null ? null : `${mpd}|${playlistKey(rep)}`;
  const [state, setState] = useState<State>({ owner, session, value: null, error: null });
  let own = state;
  if (state.owner !== owner) own = { owner, session, value: null, error: null };
  else if (state.session !== session) own = { ...state, session, error: null };
  if (own !== state) setState(own);
  const flying = useRef<AbortController | null>(null);
  /** Lu dans cette session, montré une fois `upTo` (premier rang qui n'est pas demandé) atteint. */
  const part = useRef<{ owner: string | null; value: Computed | null; upTo: number }>({ owner, value: null, upTo: MAX_COMPUTED_PAGE });

  const read = (): void => {
    if (session === null || rep === null || flying.current !== null) return;
    const ctrl = new AbortController();
    flying.current = ctrl;
    const which = rep.type === "rendition" ? { variant: 0, rendition: rep.rendition } : { variant: rep.type === "variant" ? rep.variant : 0 };
    const page = (): void => {
      const from = part.current.value?.next ?? 0;
      client.query("computed_segments", { session, ...which, from, count: MAX_COMPUTED_PAGE }, { signal: ctrl.signal }).then(
        (p) => {
          if (ctrl.signal.aborted) return;
          const rows = [...(part.current.value?.rows ?? []), ...p.rows];
          const value: Computed = { anchor: p.anchor_line, total: p.total, capped: p.capped, rows, next: from + MAX_COMPUTED_PAGE };
          part.current.value = value;
          if (value.next < part.current.upTo && value.next < value.total) {
            page();
            return;
          }
          flying.current = null;
          setState({ owner, session, value, error: null });
        },
        (e: unknown) => {
          if (ctrl.signal.aborted) return;
          flying.current = null;
          if (!isAbort(e)) setState((s) => ({ ...s, error: asFailure(e) }));
        },
      );
    };
    page();
  };

  const first = useRef(read);
  useEffect(() => {
    first.current = read;
  });
  useEffect(() => {
    if (owner === null) return;
    part.current = { owner, value: null, upTo: part.current.owner === owner ? part.current.upTo : MAX_COMPUTED_PAGE };
    first.current();
    return () => {
      flying.current?.abort();
      flying.current = null;
    };
  }, [owner, session]);

  const value = own.value;
  // Aucun segment, ou aucun dont l'URL soit calculable : rien à montrer.
  const empty = value === null || (value.rows.length === 0 && value.next >= value.total);
  const more = (): void => {
    part.current.upTo = Math.max(part.current.upTo, (value?.next ?? 0) + MAX_COMPUTED_PAGE);
    read();
  };
  return { value: empty ? null : value, error: own.error, more, retry: read };
}
