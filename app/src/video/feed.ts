// Arrivée des images demandées au moteur : `request_frame` rend un ticket, l'issue arrive par
// l'événement `frame`, puis les octets se lisent par `frame_pixels`. Les événements et les réponses
// n'ont pas d'ordre garanti entre eux (pont) : un événement `frame` peut précéder la réponse de
// `request_frame`. Les issues récentes sont donc gardées par ticket (ruling P7), et une relecture
// de l'état (`resync`, reconnexion) relit les tickets en attente par `wait_frame`.
import type { ApiError, FrameOutcome, FrameRequest, FrameTicket, SessionId } from "@contract";
import type { EngineClient } from "../api/client";
import { EngineFailure } from "../api/errors";
import type { Planes } from "./pixels";

/** Issues d'événements gardées sans demandeur connu (les plus récentes). */
const KEPT_OUTCOMES = 64;

/** Issue d'une demande : image (octets compris), échec du moteur, ou octets plus gardés. */
export type FrameResult =
  | { type: "ready"; planes: Planes }
  | { type: "failed"; error: ApiError }
  | { type: "gone"; ticket: FrameTicket };

interface Waiter {
  session: SessionId;
  resolve(o: FrameOutcome): void;
}

function key(session: SessionId, ticket: FrameTicket): string {
  return `${session}:${ticket}`;
}

export class FrameFeed {
  private readonly kept = new Map<string, FrameOutcome>();
  private readonly waiters = new Map<string, Waiter>();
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
   * transport.
   */
  async fetch(session: SessionId, ticket: FrameTicket): Promise<FrameResult> {
    const outcome = await this.outcome(session, ticket);
    if (outcome.type === "failed") return { type: "failed", error: outcome.error };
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
    return new Promise((resolve) => this.waiters.set(k, { session, resolve }));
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
      if (oldest.done !== true) this.kept.delete(oldest.value);
    }
  }

  /** Une nouvelle session clôt les attentes des précédentes (`session_closed`). */
  private dropOtherSessions(current: SessionId): void {
    for (const [k, w] of [...this.waiters]) {
      if (w.session === current) continue;
      this.waiters.delete(k);
      w.resolve({ type: "failed", error: { type: "session_closed", session: w.session } });
    }
  }

  /** Après une relecture de l'état : issue des tickets en attente relue par `wait_frame`. */
  private reread(): void {
    for (const [k, w] of [...this.waiters]) {
      const ticket = Number(k.slice(k.indexOf(":") + 1));
      this.client.answer("wait_frame", { session: w.session, ticket }).then(
        (d) => {
          if (d !== null) this.arrived(w.session, ticket, { type: "ready", descriptor: d });
        },
        (e: unknown) => {
          if (e instanceof EngineFailure) this.arrived(w.session, ticket, { type: "failed", error: e.error });
        },
      );
    }
  }
}
