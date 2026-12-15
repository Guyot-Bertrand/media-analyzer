// Démarrage du transport : `bootBackend` rend tout de suite un transport et un hôte qui délèguent à
// ceux que rendra `selectBackend`. Si le choix échoue (jeton absent, pont injoignable), la
// connexion est dite perdue et `reconnect()` (ou `online`, ou le retour de la page) relance le
// choix, sans recharger la page ; une fois le transport choisi, `reconnect()` lui est passé.
import type { Event } from "@contract";
import { TransportFailure } from "./errors";
import type {
  ByteMethod,
  ByteReq,
  DownReason,
  FileStat,
  Host,
  HostInfo,
  Method,
  ListResult,
  PathEntry,
  Req,
  Res,
  Transport,
} from "./types";

export interface Backend {
  transport: Transport;
  host: Host;
}

/** Fenêtre et document dont `online` et `visibilitychange` relancent le choix après un échec. */
export interface Wake {
  win: Window;
  doc: Document;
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
  private readonly connection = new Set<(up: boolean, reason?: DownReason) => void>();
  /** Retire les auditeurs de réveil (tant que rien n'est choisi). */
  private unwatch: (() => void) | null = null;
  /** Désabonnements auprès du transport choisi. */
  private readonly detach: (() => void)[] = [];

  constructor(
    private readonly select: () => Promise<Backend>,
    wake: Wake | undefined,
  ) {
    if (wake !== undefined) this.watchWake(wake);
    void this.start();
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

  onConnection(listener: (up: boolean, reason?: DownReason) => void): () => void {
    this.connection.add(listener);
    return () => this.connection.delete(listener);
  }

  reconnect(): Promise<boolean> {
    if (this.disposed) return Promise.resolve(false);
    if (this.backend !== null) return this.backend.transport.reconnect();
    return this.start();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.unwatch?.();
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

  /** Lance le choix du transport (ou partage celui en cours) ; vrai s'il a abouti. */
  private start(): Promise<boolean> {
    if (this.selecting !== null) return this.selecting.then(() => !this.disposed, () => false);
    const selecting = this.select();
    this.selecting = selecting;
    // Les appels en attente du choix rejettent eux-mêmes ; l'issue rendue ici ne rejette pas.
    return selecting.then(
      (b) => {
        this.selecting = null;
        if (this.disposed) {
          b.transport.dispose();
          return false;
        }
        this.backend = b;
        // Le transport choisi gère lui-même son réveil (`BridgeTransport.watchWake`).
        this.unwatch?.();
        this.unwatch = null;
        this.detach.push(
          b.transport.onEvent((e) => {
            for (const l of [...this.events]) l(e);
          }),
          b.transport.onConnection((up, reason) => this.emitConnection(up, reason)),
        );
        return true;
      },
      (e: unknown) => {
        this.selecting = null;
        if (this.disposed) return false;
        // Jeton absent ou refusé : attendu (URL sans jeton), dit par l'état `token`.
        const token = e instanceof TransportFailure && e.kind === "token";
        if (!token) console.error("engine backend unavailable", e);
        this.emitConnection(false, token ? "token" : undefined);
        return false;
      },
    );
  }

  /** Tant que rien n'est choisi, `online` et le retour de la page relancent le choix. */
  private watchWake({ win, doc }: Wake): void {
    const wake = (): void => {
      if (doc.visibilityState === "visible" && this.backend === null) void this.reconnect();
    };
    win.addEventListener("online", wake);
    doc.addEventListener("visibilitychange", wake);
    this.unwatch = () => {
      win.removeEventListener("online", wake);
      doc.removeEventListener("visibilitychange", wake);
    };
  }

  private emitConnection(up: boolean, reason?: DownReason): void {
    for (const l of [...this.connection]) l(up, reason);
  }
}

/**
 * Transport et hôte utilisables tout de suite, délégués à ceux que rendra `select` (voir l'en-tête
 * du module). L'hôte est un hôte du pont tant que le choix n'est pas fait.
 */
export function bootBackend(select: () => Promise<Backend>, wake?: Wake): Backend {
  const transport = new BootTransport(select, wake);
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
    list(dir: string): Promise<ListResult> {
      return transport.ready().then((b) => b.host.list(dir));
    },
    home(): Promise<string | null> {
      return transport.ready().then((b) => b.host.home());
    },
    info(): Promise<HostInfo> {
      return transport.ready().then((b) => b.host.info());
    },
    quit(): Promise<void> {
      return transport.ready().then((b) => b.host.quit());
    },
  };
  return { transport, host };
}
