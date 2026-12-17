// Arrivée des images demandées au moteur : `request_frame` rend un ticket, l'issue arrive par
// l'événement `frame`, puis les octets se lisent par `frame_pixels`. Les événements et les réponses
// n'ont pas d'ordre garanti entre eux (pont) : un événement `frame` peut précéder la réponse de
// `request_frame`. Les issues récentes sont donc gardées par ticket (ruling P7), et une relecture
// de l'état (`resync`, reconnexion) relit les tickets en attente par `wait_frame`.
import type { ApiError, FrameOutcome, FrameRequest, FrameTicket, SessionId } from "@contract";
import type { EngineClient } from "../api/client";
import { EngineFailure, TransportFailure } from "../api/errors";
import type { Planes } from "./pixels";

/** Issues d'événements gardées sans demandeur connu (les plus récentes). */
const KEPT_OUTCOMES = 64;
/** Tickets dont l'issue gardée a été évincée, retenus pour la relire par `wait_frame`. */
const EVICTED_KEPT = 1024;

/** Issue d'une demande : image (octets compris), échec du moteur, ou octets plus gardés. */
export type FrameResult =
  | { type: "ready"; planes: Planes }
  | { type: "failed"; error: ApiError }
  | { type: "gone"; ticket: FrameTicket };

interface Waiter {
  session: SessionId;
  resolve(o: FrameOutcome): void;
  /** Échec du transport (jamais une erreur du moteur inventée) : rejeté tel quel à l'appelant. */
  reject(e: TransportFailure): void;
}

function key(session: SessionId, ticket: FrameTicket): string {
  return `${session}:${ticket}`;
}

export class FrameFeed {
  private readonly kept = new Map<string, FrameOutcome>();
  private readonly waiters = new Map<string, Waiter>();
  private readonly evicted = new Set<string>();
  /** Plus grand numéro de session vu par un événement `session`. */
  private latestSession: SessionId | null = null;
  constructor(private readonly client: EngineClient) {}

  /**
   * Écoute les événements du client jusqu'à l'appel de la fonction rendue (qui oublie les issues
   * gardées) ; à rappeler pour écouter de nouveau (effet React rejoué).
   */
  attach(): () => void {
    const off = [
      this.client.onEvent((e) => {
        if (e.type === "frame") this.arrived(e.session, e.ticket, e.outcome);
        if (e.type === "session" && e.session !== null) this.dropOtherSessions(e.session);
      }),
      this.client.onSnapshot(() => this.reread()),
    ];
    return () => {
      for (const f of off) f();
      this.kept.clear();
    };
  }

  /** Demande l'image `request` et rend son issue, octets compris ; rejette un échec du transport. */
  async request(session: SessionId, request: FrameRequest): Promise<FrameResult> {
    let ticket: FrameTicket;
    try {
      ticket = await this.client.answer("request_frame", { session, request });
    } catch (e) {
      if (e instanceof EngineFailure) return { type: "failed", error: e.error };
      throw e;
    }
    return this.fetch(session, ticket);
  }

  /**
   * Issue d'un ticket déjà demandé (vue ou vignette), octets compris ; rejette un échec du
   * transport. `before` : attendu entre l'issue et la lecture des octets (vignettes : repos de la
   * navigation) ; faux, la lecture est abandonnée, rendue comme des octets plus gardés (`gone`).
   */
  async fetch(session: SessionId, ticket: FrameTicket, before?: () => Promise<boolean>): Promise<FrameResult> {
    const outcome = await this.outcome(session, ticket);
    if (outcome.type === "failed") return { type: "failed", error: outcome.error };
    if (before !== undefined && !(await before())) return { type: "gone", ticket };
    return this.pixels(session, ticket, outcome);
  }

  private async pixels(
    session: SessionId,
    ticket: FrameTicket,
    outcome: Extract<FrameOutcome, { type: "ready" }>,
  ): Promise<FrameResult> {
    try {
      const bytes = await this.client.bytes("frame_pixels", { session, ticket });
      if (bytes === null) return { type: "gone", ticket };
      return { type: "ready", planes: { descriptor: outcome.descriptor, bytes } };
    } catch (e) {
      if (e instanceof EngineFailure) return { type: "failed", error: e.error };
      throw e;
    }
  }

  /** Issue du ticket : déjà arrivée (gardée), ou à venir par l'événement. */
  private outcome(session: SessionId, ticket: FrameTicket): Promise<FrameOutcome> {
    const k = key(session, ticket);
    const done = this.kept.get(k);
    if (done !== undefined) {
      this.kept.delete(k);
      return Promise.resolve(done);
    }
    const waiting = new Promise<FrameOutcome>((resolve, reject) =>
      this.waiters.set(k, { session, resolve, reject }),
    );
    // Issue arrivée puis évincée avant la réponse : elle ne reviendra pas par l'événement.
    if (this.evicted.delete(k)) this.reread(k);
    return waiting;
  }

  private arrived(session: SessionId, ticket: FrameTicket, outcome: FrameOutcome): void {
    const k = key(session, ticket);
    const w = this.waiters.get(k);
    if (w !== undefined) {
      this.waiters.delete(k);
      w.resolve(outcome);
      return;
    }
    this.kept.set(k, outcome);
    if (this.kept.size > KEPT_OUTCOMES) {
      const oldest = this.kept.keys().next();
      if (oldest.done !== true) {
        this.kept.delete(oldest.value);
        this.evicted.add(oldest.value);
        if (this.evicted.size > EVICTED_KEPT) {
          const first = this.evicted.values().next();
          if (first.done !== true) this.evicted.delete(first.value);
        }
      }
    }
  }

  /**
   * Une nouvelle session clôt les attentes des précédentes (`session_closed`). Les numéros de
   * session croissent : l'événement tardif d'une session plus ancienne que la plus récente vue ne
   * clôt rien (événements et réponses n'ont pas d'ordre garanti entre eux).
   */
  private dropOtherSessions(current: SessionId): void {
    if (this.latestSession !== null && current < this.latestSession) return;
    this.latestSession = current;
    for (const [k, w] of [...this.waiters]) {
      if (w.session >= current) continue;
      this.waiters.delete(k);
      w.resolve({ type: "failed", error: { type: "session_closed", session: w.session } });
    }
  }

  /**
   * Issue d'un ticket attendu relue par `wait_frame` (tous, sans `only` : après une relecture de
   * l'état). Une issue pas encore là (`null`) reste attendue par l'événement ; un échec de la
   * relecture règle l'attente en échec (jamais d'attente sans fin pour un ticket évincé).
   */
  private reread(only?: string): void {
    for (const [k, w] of [...this.waiters]) {
      if (only !== undefined && k !== only) continue;
      const ticket = Number(k.slice(k.indexOf(":") + 1));
      this.client.answer("wait_frame", { session: w.session, ticket }).then(
        (d) => {
          if (d !== null) this.arrived(w.session, ticket, { type: "ready", descriptor: d });
        },
        (e: unknown) => {
          if (e instanceof EngineFailure) {
            this.arrived(w.session, ticket, { type: "failed", error: e.error });
          } else if (only !== undefined) {
            // Ticket évincé dont la relecture échoue (transport) : pas d'autre voie pour son issue ;
            // l'échec du transport est rendu tel quel (jamais une erreur du moteur inventée).
            const waiting = this.waiters.get(k);
            if (waiting === undefined) return;
            this.waiters.delete(k);
            waiting.reject(
              e instanceof TransportFailure ? e : new TransportFailure("other", e instanceof Error ? e.message : String(e)),
            );
          }
        },
      );
    }
  }
}
