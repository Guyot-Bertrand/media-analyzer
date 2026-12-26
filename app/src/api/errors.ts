// Échecs de la couche `api` : erreur rendue par le moteur (`ApiError` du contrat) ou échec du
// transport (connexion, requête refusée par le pont, requête absente du mock…).
import type { ApiError } from "@contract";

/** Erreur rendue par le moteur. */
export class EngineFailure extends Error {
  constructor(readonly error: ApiError) {
    super(`engine error: ${error.type}`);
    this.name = "EngineFailure";
  }
}

/** Genres d'échec du transport ; `unknown_method`, `bad_request` et `bytes_method` sont ceux du pont. */
export type TransportFailureKind =
  | "disconnected"
  /** Le pont exige un jeton que l'onglet n'a pas, ou refuse celui donné (connexion impossible). */
  | "token"
  | "unknown_method"
  | "bad_request"
  | "bytes_method"
  | "mock_miss"
  | "http"
  /** Échec inattendu, hors des genres ci-dessus. */
  | "other";

/** Échec du transport, hors moteur ; `status` : statut HTTP d'une réponse en échec (`http`). */
export class TransportFailure extends Error {
  constructor(
    readonly kind: TransportFailureKind,
    readonly detail: string,
    readonly status: number | null = null,
  ) {
    super(`${kind}: ${detail}`);
    this.name = "TransportFailure";
  }
}

/** Rejet d'une requête abandonnée par son `AbortSignal` (`DOMException` « AbortError »). */
export function isAbort(e: unknown): boolean {
  return e instanceof DOMException && e.name === "AbortError";
}

/**
 * Lecture d'une session close (remplacée par celle d'une analyse, ou fermée) : rien à dire à
 * l'utilisateur, la session suivante la refait.
 */
export function isSessionClosed(e: unknown): boolean {
  return e instanceof EngineFailure && e.error.type === "session_closed";
}

/** Erreur d'abandon, rendue par une requête annulée par son signal. */
export function abortError(): DOMException {
  return new DOMException("query aborted", "AbortError");
}

/**
 * Échec d'une promesse du moteur, tel que les vues le montrent : l'échec du moteur ou du transport
 * tel quel ; toute autre exception devient un échec du transport `other` (son message gardé). Seule
 * conversion de l'interface (revue finale V-m2).
 */
export function asFailure(e: unknown): EngineFailure | TransportFailure {
  if (e instanceof EngineFailure || e instanceof TransportFailure) return e;
  return new TransportFailure("other", e instanceof Error ? e.message : String(e));
}
