// Données d'une vue : requête à `Reply` du moteur. La dernière valeur reçue pour la même session
// reste disponible (`previous`) pendant le chargement suivant et après un échec, que la vue affiche
// sur place (jamais en dialogue modal) ; jamais celle d'une autre session.
//
// Règle unique de relance :
// - la requête change (autre JSON), `attempt` ou `version` changent : la lecture en vol est
//   abandonnée (sa tâche annulée) et la nouvelle part aussitôt ;
// - `refreshOn` reconnaît un événement (simple rafraîchissement, jusqu'à 10 par seconde pour la
//   progression) : la lecture en vol n'est jamais abandonnée ; une fois réglée (prête ou en échec),
//   la donnée est relue une seule fois si au moins un tel événement est arrivé entre-temps ;
// - session close pendant la lecture (une analyse la remplace) : la lecture reste en attente, jamais
//   en échec ; la requête de la session suivante la remplace.
import type { Event, SessionId } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { asFailure, EngineFailure, isAbort, isSessionClosed, TransportFailure } from "../api/errors";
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


/** Valeur à afficher : la réponse, sinon la précédente de la même session (chargement, échec). */
export function valueOf<T>(q: QueryState<T>): T | null {
  switch (q.status) {
    case "idle":
      return null;
    case "ready":
      return q.value;
    default:
      return q.previous;
  }
}

/** Échec de la dernière lecture, s'il y en a un. */
export function errorOf<T>(q: QueryState<T>): EngineFailure | TransportFailure | null {
  return q.status === "error" ? q.error : null;
}

export type EngineQueryOptions = {
  /** Essai : le changer relance la requête (bouton « Réessayer » après un échec). */
  attempt?: number;
} & (
  | {
      shared?: false;
      refreshOn?: (e: Event) => boolean;
      /**
       * Version des données attendue : la changer relance la requête (par exemple la génération de
       * la structure et les compteurs du rapport). Comparée en égalité seulement.
       */
      version?: string;
    }
  | {
      /**
       * Lecture partagée avec les autres vues (`EngineClient.queryShared`) : réponses définitives
       * seulement, d'où l'exclusion de `refreshOn` et de `version` (une relecture rendrait la valeur
       * gardée).
       */
      shared: true;
      refreshOn?: never;
      version?: never;
    }
);

export function useEngineQuery<M extends ReplyMethod>(
  method: M,
  request: Req<M> | null,
  opts: EngineQueryOptions = {},
): QueryState<ReplyValue<M>> {
  const client = useClient();
  /** Rafraîchissements demandés par `refreshOn` (événements reconnus). */
  const [wanted, setWanted] = useState(0);
  /** Rafraîchissement lu par la requête courante (rattrape `wanted` une fois la lecture réglée). */
  const [tick, setTick] = useState(0);
  const [settled, setSettled] = useState<Settled<ReplyValue<M>> | null>(null);
  // Requêtes égales (même JSON) : même clé, pas de nouvel appel.
  const requestKey = request === null ? null : JSON.stringify(request);
  const key =
    requestKey === null ? null : `${method} ${requestKey} #${tick}:${opts.attempt ?? 0}:${opts.version ?? ""}`;

  const shared = opts.shared === true;

  const refreshOn = useRef(opts.refreshOn);
  // À jour dès la validation du rendu (un événement reçu avant un effet différé verrait l'ancien).
  useLayoutEffect(() => {
    refreshOn.current = opts.refreshOn;
  });
  useEffect(
    () =>
      client.onEvent((e) => {
        if (refreshOn.current?.(e) === true) setWanted((w) => w + 1);
      }),
    [client],
  );

  useEffect(() => {
    if (key === null || requestKey === null) return;
    const req = JSON.parse(requestKey) as Req<M>;
    const session = sessionOf(req);
    const ctrl = new AbortController();
    const read = { signal: ctrl.signal };
    (shared ? client.queryShared(method, req, read) : client.query(method, req, read)).then(
      (value) => {
        if (!ctrl.signal.aborted) {
          setSettled({ key, outcome: { ok: true, value }, last: { value, session } });
        }
      },
      (e: unknown) => {
        if (ctrl.signal.aborted || isAbort(e) || isSessionClosed(e)) return;
        setSettled((prev) => ({
          key,
          outcome: { ok: false, error: asFailure(e) },
          last: prev?.last ?? null,
        }));
      },
    );
    return () => ctrl.abort();
  }, [client, method, key, requestKey, shared]);

  // Lecture réglée (ou aucune) : les rafraîchissements arrivés pendant elle sont relus en une fois
  // (état ajusté pendant le rendu, d'après le rendu précédent).
  const inFlight = key !== null && (settled === null || settled.key !== key);
  if (!inFlight && tick !== wanted) setTick(wanted);

  if (key === null || request === null) return { status: "idle" };
  // Une valeur d'une autre session (autre fichier) n'est jamais montrée.
  const last = settled?.last ?? null;
  const previous = last !== null && last.session === sessionOf(request) ? last.value : null;
  if (settled === null || settled.key !== key) return { status: "loading", previous };
  if (settled.outcome.ok) return { status: "ready", value: settled.outcome.value };
  return { status: "error", error: settled.outcome.error, previous };
}
