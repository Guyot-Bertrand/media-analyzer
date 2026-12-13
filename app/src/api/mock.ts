// Mock d'enregistrements : rejoue `contract/recordings/*.json` (scénarios enregistrés sur le vrai
// moteur par `cargo xtask mock record`), pour les tests rapides sans moteur. Une requête absente de
// l'enregistrement rejette `mock_miss` ; le mock n'invente jamais de valeur, ni d'octets.
//
// Ce module n'est jamais importé statiquement par le code de l'application : seulement par un
// import dynamique en mode mock, pour rester hors de la construction servie par le pont.
import type { ApiError, Event, SessionId } from "@contract";
import { EngineFailure, TransportFailure } from "./errors";
import type { ByteMethod, ByteReq, Host, Method, Req, Res, Transport } from "./types";

/** Appel enregistré : réponse ou erreur du moteur. */
export interface RecordedCall {
  method: Method;
  request: unknown;
  response?: unknown;
  error?: ApiError;
}

/** Scénario enregistré sur un fichier du corpus généré. */
export interface Recording {
  api_version: number;
  file: string;
  calls: RecordedCall[];
  events: Event[];
}

const loaders = import.meta.glob<Recording>("../../../contract/recordings/*.json", {
  import: "default",
});

/** Enregistrements du contrat, par nom de fichier sans extension (`ts_ref`…). */
export async function loadRecordings(): Promise<Map<string, Recording>> {
  const entries = await Promise.all(
    Object.entries(loaders).map(async ([path, load]): Promise<[string, Recording]> => {
      const name = path.slice(path.lastIndexOf("/") + 1).replace(/\.json$/, "");
      return [name, await load()];
    }),
  );
  return new Map(entries.sort(([a], [b]) => a.localeCompare(b)));
}

/**
 * JSON canonique d'une requête : clés triées, champs `null` ou absents retirés des objets (un
 * champ optionnel du contrat peut être omis ou `null`). Les éléments des tableaux restent.
 */
export function canonicalJson(v: unknown): string {
  return JSON.stringify(canonical(v));
}

function canonical(v: unknown): unknown {
  if (Array.isArray(v)) {
    return v.map((x) => (x === undefined ? null : canonical(x)));
  }
  if (typeof v === "object" && v !== null) {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(v).sort()) {
      const x = (v as Record<string, unknown>)[key];
      if (x !== null && x !== undefined) out[key] = canonical(x);
    }
    return out;
  }
  return v;
}

function keyOf(method: string, request: unknown): string {
  return `${method} ${canonicalJson(request)}`;
}

function sessionOfEvent(e: Event): SessionId | null {
  if (e.type === "job") return e.job.session;
  if ("session" in e) return e.session;
  return null;
}

export class MockTransport implements Transport {
  /** Réponses par requête canonique, dans l'ordre enregistré ; la dernière se répète. */
  private readonly replies = new Map<string, { calls: RecordedCall[]; next: number }>();
  private readonly events = new Set<(e: Event) => void>();
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private opened = false;

  constructor(private readonly rec: Recording) {
    for (const call of rec.calls) {
      const key = keyOf(call.method, call.request);
      const entry = this.replies.get(key);
      if (entry === undefined) {
        this.replies.set(key, { calls: [call], next: 0 });
      } else {
        entry.calls.push(call);
      }
    }
  }

  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>> {
    const key = keyOf(method, request);
    const entry = this.replies.get(key);
    const recorded = entry?.calls[Math.min(entry.next, entry.calls.length - 1)];
    if (entry === undefined || recorded === undefined) {
      return Promise.reject(
        new TransportFailure("mock_miss", `${key} not recorded in ${this.rec.file}`),
      );
    }
    entry.next += 1;
    if (recorded.error !== undefined) {
      return Promise.reject(new EngineFailure(structuredClone(recorded.error)));
    }
    const response = structuredClone(recorded.response ?? null) as Res<M>;
    if (method === "open") {
      this.emitAfterOpen(response as SessionId);
    }
    return Promise.resolve(response);
  }

  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null> {
    return Promise.reject(
      new TransportFailure("mock_miss", `${keyOf(method, request)}: the mock has no bytes`),
    );
  }

  onEvent(listener: (e: Event) => void): () => void {
    this.events.add(listener);
    return () => this.events.delete(listener);
  }

  /** Le mock est toujours « connecté » : l'auditeur l'apprend aussitôt. */
  onConnection(listener: (up: boolean) => void): () => void {
    listener(true);
    return () => undefined;
  }

  dispose(): void {
    for (const t of this.timers) clearTimeout(t);
    this.timers.clear();
    this.events.clear();
  }

  /**
   * Après la réponse d'`open`, émet les événements enregistrés de la session ouverte (et, à la
   * première ouverture, ceux qui ne citent aucune session), dans l'ordre enregistré.
   */
  private emitAfterOpen(session: SessionId): void {
    const first = !this.opened;
    this.opened = true;
    const events = this.rec.events.filter((e) => {
      const s = sessionOfEvent(e);
      return s === session || (s === null && first);
    });
    const timer = setTimeout(() => {
      this.timers.delete(timer);
      for (const e of events) {
        for (const l of [...this.events]) l(structuredClone(e));
      }
    }, 0);
    this.timers.add(timer);
  }
}

/** Hôte du mock : aucun fichier local. */
export const mockHost: Host = {
  kind: "mock",
  stat: () => Promise.resolve(null),
  complete: () => Promise.resolve([]),
  canDropFiles: false,
};
