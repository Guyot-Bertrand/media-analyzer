// Données d'une vue : requête à `Reply` du moteur, relancée quand la requête change (la précédente
// est abandonnée, sa tâche annulée) ou quand `refreshOn` reconnaît un événement. La dernière valeur
// reçue pour la même session reste disponible (`previous`) pendant le chargement suivant et après
// un échec, que la vue affiche sur place (jamais en dialogue modal) ; jamais celle d'une autre
// session.
import type { Event, SessionId } from "@contract";
import { useEffect, useRef, useState } from "react";
import { EngineFailure, TransportFailure, isAbort } from "../api/errors";
import type { Req, ReplyMethod, ReplyValue } from "../api/types";
import { useClient } from "../store/context";

export type QueryState<T> =
  | { status: "idle" }
  | { status: "loading"; previous: T | null }
  | { status: "ready"; value: T }
  | { status: "error"; error: EngineFailure | TransportFailure; previous: T | null };

/** Issue de la dernière requête réglée, pour la clé `key`. */
interface Settled<T> {
  key: string;
  outcome: { ok: true; value: T } | { ok: false; error: EngineFailure | TransportFailure };
  /** Dernière valeur reçue, toutes requêtes confondues, et la session de sa requête. */
  last: { value: T; session: SessionId } | null;
}

/** Toutes les requêtes à `Reply` citent leur session (vérifié à la compilation). */
function sessionOf(request: { session: SessionId }): SessionId {
  return request.session;
}

function asFailure(e: unknown): EngineFailure | TransportFailure {
  if (e instanceof EngineFailure || e instanceof TransportFailure) return e;
  return new TransportFailure("bad_request", e instanceof Error ? e.message : String(e));
}

export function useEngineQuery<M extends ReplyMethod>(
  method: M,
  request: Req<M> | null,
  opts: {
    refreshOn?: (e: Event) => boolean;
    /** Essai : le changer relance la requête (bouton « Réessayer » après un échec). */
    attempt?: number;
    /**
     * Version des données attendue : la changer relance la requête (par exemple la génération de
     * la structure et les compteurs du rapport). Comparée en égalité seulement.
     */
    version?: string;
  } = {},
): QueryState<ReplyValue<M>> {
  const client = useClient();
  const [tick, setTick] = useState(0);
  const [settled, setSettled] = useState<Settled<ReplyValue<M>> | null>(null);
  // Requêtes égales (même JSON) : même clé, pas de nouvel appel.
  const requestKey = request === null ? null : JSON.stringify(request);
  const key =
    requestKey === null ? null : `${method} ${requestKey} #${tick}:${opts.attempt ?? 0}:${opts.version ?? ""}`;

  const refreshOn = useRef(opts.refreshOn);
  useEffect(() => {
    refreshOn.current = opts.refreshOn;
  });
  useEffect(
    () =>
      client.onEvent((e) => {
        if (refreshOn.current?.(e) === true) setTick((t) => t + 1);
      }),
    [client],
  );

  useEffect(() => {
    if (key === null || requestKey === null) return;
    const req = JSON.parse(requestKey) as Req<M>;
    const session = sessionOf(req);
    const ctrl = new AbortController();
    client.query(method, req, { signal: ctrl.signal }).then(
      (value) => {
        if (!ctrl.signal.aborted) {
          setSettled({ key, outcome: { ok: true, value }, last: { value, session } });
        }
      },
      (e: unknown) => {
        if (ctrl.signal.aborted || isAbort(e)) return;
        setSettled((prev) => ({
          key,
          outcome: { ok: false, error: asFailure(e) },
          last: prev?.last ?? null,
        }));
      },
    );
    return () => ctrl.abort();
  }, [client, method, key, requestKey]);

  if (key === null || request === null) return { status: "idle" };
  // Une valeur d'une autre session (autre fichier) n'est jamais montrée.
  const last = settled?.last ?? null;
  const previous = last !== null && last.session === sessionOf(request) ? last.value : null;
  if (settled === null || settled.key !== key) return { status: "loading", previous };
  if (settled.outcome.ok) return { status: "ready", value: settled.outcome.value };
  return { status: "error", error: settled.outcome.error, previous };
}
