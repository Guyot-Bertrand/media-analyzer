// Segments calculés de la Representation choisie (DASH.SEG.02), lus par pages de `MAX_COMPUTED_PAGE`
// rangs : la première aussitôt, les suivantes à la demande. Les pages lues, de chaque Representation,
// sont gardées pour tout le manifeste (`mpdView` du store) : une session ouverte par une analyse
// partage son texte, l'heure de sa fenêtre et ses rangs. Une page demandée et pas reçue (session
// remplacée, vue quittée) est redemandée ; ce n'est pas une erreur à montrer.
import { MAX_COMPUTED_PAGE, type ManifestRef, type SessionId } from "@contract";
import { useEffect, useRef } from "react";
import { asFailure, isAbort, isSessionClosed } from "../../api/errors";
import { useApp, useAppStore, useClient } from "../../store/context";
import type { ComputedPages } from "../../store/manifestView";
import type { Failure } from "../EmptyState/EmptyState";
import { playlistKey } from "./manifest";
import type { Computed } from "./mpd";

const NOTHING: ComputedPages = { value: null, error: null, asked: false };

export interface ComputedSegments {
  /** `null` : rien de lu, ou rien à calculer. */
  value: Computed | null;
  error: Failure | null;
  /** Lit la page suivante, ou relit celle qui a échoué ; sans effet pendant une lecture. */
  more: () => void;
}

/** `mpd` : le manifeste, le même d'une session à l'autre ; `rep` : variante ou rendu, `null` : rien à calculer. */
export function useComputed(session: SessionId | null, mpd: SessionId, rep: ManifestRef | null): ComputedSegments {
  const client = useClient();
  const store = useAppStore();
  const key = rep === null ? null : playlistKey(rep);
  const view = useApp((s) => s.mpdView);
  const { value, error, asked } = (view?.owner === mpd && key !== null ? view.pages.get(key) : undefined) ?? NOTHING;
  // Aucun segment, ou aucun dont l'URL soit calculable : rien à montrer.
  const shown = value === null || (value.rows.length === 0 && value.next >= value.total) ? null : value;
  const flying = useRef<AbortController | null>(null);

  const read = (): void => {
    if (session === null || rep === null || key === null || flying.current !== null) return;
    const ctrl = new AbortController();
    flying.current = ctrl;
    const from = shown?.next ?? 0;
    const which = rep.type === "rendition" ? { variant: 0, rendition: rep.rendition } : { variant: rep.type === "variant" ? rep.variant : 0 };
    const put = (next: Partial<ComputedPages>): void =>
      store.getState().keepMpdView(mpd, (v) => ({ pages: new Map(v.pages).set(key, { ...(v.pages.get(key) ?? NOTHING), ...next }) }));
    put({ asked: true });
    client.query("computed_segments", { session, ...which, from, count: MAX_COMPUTED_PAGE }, { signal: ctrl.signal }).then(
      (page) => {
        if (ctrl.signal.aborted) return;
        flying.current = null;
        const rows = [...(shown?.rows ?? []), ...page.rows];
        put({ value: { anchor: page.anchor_line, total: page.total, capped: page.capped, rows, next: from + MAX_COMPUTED_PAGE }, error: null, asked: false });
      },
      (e: unknown) => {
        if (ctrl.signal.aborted) return;
        flying.current = null;
        if (!isAbort(e) && !isSessionClosed(e)) put({ error: asFailure(e), asked: false });
      },
    );
  };

  /** Rien à montrer, page demandée et pas reçue, ou en échec : à lire. Sinon, rien. */
  const resume = (): void => {
    if (shown === null || error !== null || asked) read();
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
  }, [key, session]);

  return { value: shown, error, more: read };
}
