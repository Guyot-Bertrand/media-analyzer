// Démarrage du transport : `bootBackend` rend tout de suite un transport et un hôte qui délèguent à
// ceux que rendra `selectBackend`. Si le choix échoue (jeton absent, pont injoignable), la
// connexion est dite perdue et `reconnect()` relance le choix, sans recharger la page ; une fois le
// transport choisi, `reconnect()` lui est passé.
import type { Event } from "@contract";
import { TransportFailure } from "./errors";
import type {
  ByteMethod,
  ByteReq,
  FileStat,
  Host,
  Method,
  PathEntry,
  Req,
  Res,
  Transport,
} from "./types";

export interface Backend {
  transport: Transport;
  host: Host;
}

function notConnected(): TransportFailure {
  return new TransportFailure("disconnected", "transport non choisi");
}

/** Transport qui attend le choix du transport réel, et le relance après un échec. */
class BootTransport implements Transport {
  /** Transport et hôte choisis. */
  backend: Backend | null = null;
  /** Choix en cours (`null` : aucun, ou le dernier a échoué). */
  private selecting: Promise<Backend> | null = null;
  private disposed = false;
  private readonly events = new Set<(e: Event) => void>();
  private readonly connection = new Set<(up: boolean) => void>();
  /** Désabonnements auprès du transport choisi. */
  private readonly detach: (() => void)[] = [];

  constructor(private readonly select: () => Promise<Backend>) {
    this.start();
  }

  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>> {
    return this.ready().then((b) => b.transport.call(method, request));
  }

  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null> {
    return this.ready().then((b) => b.transport.bytes(method, request));
  }

  onEvent(listener: (e: Event) => void): () => void {
    this.events.add(listener);
    return () => this.events.delete(listener);
  }

  onConnection(listener: (up: boolean) => void): () => void {
    this.connection.add(listener);
    return () => this.connection.delete(listener);
  }

  reconnect(): void {
    if (this.disposed) return;
    if (this.backend !== null) {
      this.backend.transport.reconnect();
    } else if (this.selecting === null) {
      this.start();
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const off of this.detach.splice(0)) off();
    this.backend?.transport.dispose();
    this.events.clear();
    this.connection.clear();
  }

  /** Transport choisi, en l'attendant s'il est en cours de choix ; `disconnected` sinon. */
  ready(): Promise<Backend> {
    if (this.disposed) return Promise.reject(notConnected());
    if (this.backend !== null) return Promise.resolve(this.backend);
    if (this.selecting !== null) return this.selecting;
    return Promise.reject(notConnected());
  }

  private start(): void {
    const selecting = this.select();
    this.selecting = selecting;
    selecting.then(
      (b) => {
        this.selecting = null;
        if (this.disposed) {
          b.transport.dispose();
          return;
        }
        this.backend = b;
        this.detach.push(
          b.transport.onEvent((e) => {
            for (const l of [...this.events]) l(e);
          }),
          b.transport.onConnection((up) => this.emitConnection(up)),
        );
      },
      (e: unknown) => {
        this.selecting = null;
        if (this.disposed) return;
        console.error("engine backend unavailable", e);
        this.emitConnection(false);
      },
    );
    // Les appels en attente du choix rejettent eux-mêmes ; pas de rejet non géré ici.
    selecting.catch(() => undefined);
  }

  private emitConnection(up: boolean): void {
    for (const l of [...this.connection]) l(up);
  }
}

/**
 * Transport et hôte utilisables tout de suite, délégués à ceux que rendra `select` (voir l'en-tête
 * du module). L'hôte est un hôte du pont tant que le choix n'est pas fait.
 */
export function bootBackend(select: () => Promise<Backend>): Backend {
  const transport = new BootTransport(select);
  const host: Host = {
    get kind() {
      return transport.backend?.host.kind ?? "bridge";
    },
    get canDropFiles() {
      return transport.backend?.host.canDropFiles ?? false;
    },
    stat(path: string): Promise<FileStat | null> {
      return transport.ready().then((b) => b.host.stat(path));
    },
    complete(prefix: string): Promise<PathEntry[]> {
      return transport.ready().then((b) => b.host.complete(prefix));
    },
  };
  return { transport, host };
}
