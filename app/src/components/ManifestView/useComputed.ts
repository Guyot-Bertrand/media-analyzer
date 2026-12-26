// Segments calculés de la Representation choisie (DASH.SEG.02), lus par pages de `MAX_COMPUTED_PAGE`
// rangs : la première aussitôt, les suivantes à la demande. Les pages lues, de chaque Representation,
// valent pour tout le manifeste : une session ouverte par une analyse partage son texte, l'heure de sa
// fenêtre et ses rangs. Une lecture en vol au changement de session est refaite dans la nouvelle.
import { MAX_COMPUTED_PAGE, type ManifestRef, type SessionId } from "@contract";
import { useEffect, useRef, useState } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { useClient } from "../../store/context";
import type { Failure } from "../EmptyState/EmptyState";
import { playlistKey } from "./manifest";
import type { Computed } from "./mpd";

/** Ce qui est lu d'une Representation. */
interface Pages {
  value: Computed | null;
  error: Failure | null;
}

const NOTHING: Pages = { value: null, error: null };
const NONE: ReadonlyMap<string, Pages> = new Map();

export interface ComputedSegments {
  /** `null` : rien de lu, ou rien à calculer. */
  value: Computed | null;
  error: Failure | null;
  /** Lit la page suivante, ou relit celle qui a échoué ; sans effet pendant une lecture. */
  more: () => void;
}

/** `mpd` : le même d'une session à l'autre ; `rep` : variante ou rendu, `null` : rien à calculer. */
export function useComputed(session: SessionId | null, mpd: string, rep: ManifestRef | null): ComputedSegments {
  const client = useClient();
  const key = session === null || rep === null ? null : playlistKey(rep);
  const [state, setState] = useState<{ mpd: string; reps: ReadonlyMap<string, Pages> }>({ mpd, reps: NONE });
  if (state.mpd !== mpd) setState({ mpd, reps: NONE });
  const { value, error } = (state.mpd === mpd && key !== null ? state.reps.get(key) : undefined) ?? NOTHING;
  // Aucun segment, ou aucun dont l'URL soit calculable : rien à montrer.
  const shown = value === null || (value.rows.length === 0 && value.next >= value.total) ? null : value;
  const flying = useRef<AbortController | null>(null);
  /** Representation (et MPD) dont une page est demandée et pas encore reçue. */
  const asked = useRef<string | null>(null);

  const read = (): void => {
    if (session === null || rep === null || key === null || flying.current !== null) return;
    const ctrl = new AbortController();
    flying.current = ctrl;
    asked.current = `${mpd}|${key}`;
    const from = shown?.next ?? 0;
    const which = rep.type === "rendition" ? { variant: 0, rendition: rep.rendition } : { variant: rep.type === "variant" ? rep.variant : 0 };
    const settle = (next: Partial<Pages>): void => {
      asked.current = null;
      setState((s) => (s.mpd === mpd ? { mpd, reps: new Map(s.reps).set(key, { ...(s.reps.get(key) ?? NOTHING), ...next }) } : s));
    };
    client.query("computed_segments", { session, ...which, from, count: MAX_COMPUTED_PAGE }, { signal: ctrl.signal }).then(
      (page) => {
        if (ctrl.signal.aborted) return;
        flying.current = null;
        const rows = [...(shown?.rows ?? []), ...page.rows];
        settle({ value: { anchor: page.anchor_line, total: page.total, capped: page.capped, rows, next: from + MAX_COMPUTED_PAGE }, error: null });
      },
      (e: unknown) => {
        if (ctrl.signal.aborted) return;
        flying.current = null;
        if (!isAbort(e)) settle({ error: asFailure(e) });
      },
    );
  };

  /** Rien à montrer, page demandée à une autre session, ou en échec : à lire. Sinon, rien. */
  const resume = (): void => {
    if (shown === null || error !== null || asked.current === `${mpd}|${key}`) read();
  };
  const latest = useRef(resume);
  useEffect(() => {
    latest.current = resume;
  });
  useEffect(() => {
    if (key === null) return;
    latest.current();
    return () => {
      flying.current?.abort();
      flying.current = null;
    };
  }, [mpd, key, session]);

  return { value: shown, error, more: read };
}
