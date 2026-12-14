// Transport factice des tests de la couche `api` : chaque méthode répond par le gestionnaire
// donné (valeur ou `ApiError`), les octets par `onBytes` (sans gestionnaire : `null`), les
// événements et la connexion sont émis par le test.
import type { ApiError, Event } from "@contract";
import { EngineFailure, TransportFailure } from "../api/errors";
import type { ByteMethod, ByteReq, Method, Req, Res, Transport } from "../api/types";

type Handler<M extends Method> = (r: Req<M>) => Res<M> | Promise<Res<M> | ApiError> | ApiError;

/** Genres d'`ApiError` (toutes les variantes du contrat, exhaustivité vérifiée à la compilation). */
const API_ERROR_TYPES: Record<ApiError["type"], true> = {
  no_session: true,
  session_closed: true,
  not_ready: true,
  unknown_video: true,
  unknown_job: true,
  unknown_frame: true,
  invalid_request: true,
  cancelled: true,
  io: true,
  not_decodable: true,
  decode: true,
  unsupported: true,
  workspace: true,
  settings_changed: true,
  internal: true,
};

function isApiError(v: unknown): v is ApiError {
  return (
    typeof v === "object" &&
    v !== null &&
    "type" in v &&
    typeof v.type === "string" &&
    Object.hasOwn(API_ERROR_TYPES, v.type)
  );
}

export class FakeTransport implements Transport {
  /** Appels reçus, dans l'ordre, notés au moment de l'appel. */
  readonly calls: { method: Method; request: unknown }[] = [];
  disposed = false;
  /** Nombre d'appels de `reconnect()`. */
  reconnects = 0;
  /** Issue rendue par `reconnect()` ; `null` : promesse laissée en attente (`settleReconnect`). */
  reconnectResult: boolean | null = true;
  private pendingReconnect: ((ok: boolean) => void)[] = [];
  private readonly handlers = new Map<Method, (r: unknown) => unknown>();
  private bytesHandler: ((method: ByteMethod, request: unknown) => ArrayBuffer | null | ApiError) | null =
    null;
  private readonly events = new Set<(e: Event) => void>();
  private readonly connection = new Set<(up: boolean) => void>();

  on<M extends Method>(m: M, h: Handler<M>): this {
    this.handlers.set(m, h as (r: unknown) => unknown);
    return this;
  }

  /** Gestionnaire des méthodes d'octets : octets, `null` (plus gardés) ou `ApiError`. */
  onBytes(h: (method: ByteMethod, request: unknown) => ArrayBuffer | null | ApiError): this {
    this.bytesHandler = h;
    return this;
  }

  emit(e: Event): void {
    for (const l of [...this.events]) l(e);
  }

  /** Émet un changement d'état de la connexion. */
  connect(up: boolean): void {
    for (const l of [...this.connection]) l(up);
  }

  async call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>> {
    this.calls.push({ method, request });
    const handler = this.handlers.get(method);
    if (handler === undefined) {
      throw new TransportFailure("unknown_method", method);
    }
    const out = await handler(request);
    if (isApiError(out)) {
      throw new EngineFailure(out);
    }
    return out as Res<M>;
  }

  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null> {
    const out = this.bytesHandler === null ? null : this.bytesHandler(method, request);
    if (out !== null && !(out instanceof ArrayBuffer)) return Promise.reject(new EngineFailure(out));
    return Promise.resolve(out);
  }

  onEvent(listener: (e: Event) => void): () => void {
    this.events.add(listener);
    return () => this.events.delete(listener);
  }

  onConnection(listener: (up: boolean) => void): () => void {
    this.connection.add(listener);
    return () => this.connection.delete(listener);
  }

  reconnect(): Promise<boolean> {
    this.reconnects += 1;
    const result = this.reconnectResult;
    if (result !== null) return Promise.resolve(result);
    return new Promise((resolve) => this.pendingReconnect.push(resolve));
  }

  /** Règle les `reconnect()` en attente. */
  settleReconnect(ok: boolean): void {
    for (const r of this.pendingReconnect.splice(0)) r(ok);
  }

  dispose(): void {
    this.disposed = true;
    this.events.clear();
    this.connection.clear();
  }
}
