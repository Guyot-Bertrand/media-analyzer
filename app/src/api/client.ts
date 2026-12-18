// `EngineClient` : seule porte de l'interface vers le moteur, au-dessus d'un `Transport`. Elle gère,
// pour tous les transports, ce qui est propre au contrat : réponses différées résolues par
// `job_result`, `resync` et reconnexion (relire l'état), sessions fermées, annulation
// (`cancel_job`), et lectures partagées entre plusieurs vues (`queryShared`).
import type {
  Answer,
  ApiError,
  Event,
  JobId,
  JobInfo,
  JobResult,
  Jobs,
  Lifecycle,
  Reply,
  Session,
  SessionId,
} from "@contract";
import { EngineFailure, TransportFailure, abortError } from "./errors";
import type {
  AnswerMethod,
  AnswerValue,
  ByteMethod,
  ByteReq,
  DownReason,
  Method,
  Req,
  ReplyMethod,
  ReplyValue,
  Res,
  Transport,
} from "./types";

/** État relu du moteur : session, tâches de la session (s'il y en a une), journal. */
export interface Snapshot {
  session: Session;
  jobs: Jobs | null;
  lifecycle: Lifecycle;
}

export interface QueryOptions {
  signal?: AbortSignal;
}

/** Nombre de fins de tâches gardées pour une réponse différée arrivée après sa fin. */
const FINISHED_JOBS_KEPT = 256;

const FINAL_STATES: ReadonlySet<JobInfo["state"]> = new Set(["done", "failed", "cancelled"]);

/** Requête `query` en vol, de l'appel à la livraison de sa valeur. */
interface InFlight {
  readonly method: ReplyMethod;
  readonly session: SessionId;
  /** Tâche de la réponse différée, une fois connue. */
  job: JobId | null;
  /** `job_result` demandé. */
  fetching: boolean;
  /** Abandonnée par son signal (la tâche se fait annuler dès qu'elle est connue). */
  aborted: boolean;
  settled: boolean;
  resolve(v: unknown): void;
  reject(e: unknown): void;
  detach(): void;
}

/** Valeurs partagées gardées (`queryShared`) : l'image courante et la précédente. */
const SHARED_VALUES_KEPT = 2;

/** Lecteur d'une lecture partagée. */
interface SharedReader {
  resolve(v: unknown): void;
  reject(e: unknown): void;
  /**
   * Relit après une lecture remplacée dans le moteur avant d'aboutir ; `null` une fois la relance
   * faite (une seule par lecteur).
   */
  readonly reread: (() => void) | null;
  detach(): void;
}

/** Lecture partagée en vol ; annulée quand son dernier lecteur l'abandonne. */
interface SharedRead {
  readonly session: SessionId;
  readonly readers: Set<SharedReader>;
  readonly ctrl: AbortController;
}

/**
 * Lecture différée remplacée dans le moteur par une requête plus récente de la même méthode : tâche
 * annulée, ou finie puis retirée avant la lecture de son résultat.
 */
function replacedByEngine(e: unknown): boolean {
  return e instanceof EngineFailure && (e.error.type === "cancelled" || e.error.type === "unknown_job");
}

/** Toutes les requêtes à `Reply` ou à `Answer` citent leur session (vérifié à la compilation). */
function sessionOf(request: { session: SessionId }): SessionId {
  return request.session;
}

function disposed(): TransportFailure {
  return new TransportFailure("disconnected", "client disposed");
}

/** Un auditeur qui lève n'interrompt ni le client ni les auditeurs suivants. */
function notify<T>(listeners: Iterable<(v: T) => void>, v: T): void {
  for (const l of [...listeners]) {
    try {
      l(v);
    } catch (e) {
      console.error("engine client listener failed", e);
    }
  }
}

function sessionClosed(session: SessionId): EngineFailure {
  return new EngineFailure({ type: "session_closed", session });
}

export class EngineClient {
  private readonly inflight = new Set<InFlight>();
  private readonly byJob = new Map<JobId, InFlight>();
  /** Dernières fins de tâches reçues (ordre d'arrivée), clé : numéro de tâche. */
  private readonly finished = new Map<JobId, JobInfo>();
  /** Lectures partagées en vol, clé : méthode et requête JSON (la session y est). */
  private readonly sharedReads = new Map<string, SharedRead>();
  /** Dernières valeurs partagées reçues (ordre d'arrivée), même clé. */
  private readonly sharedValues = new Map<string, { session: SessionId; value: unknown }>();
  private readonly eventListeners = new Set<(e: Event) => void>();
  private readonly snapshotListeners = new Set<(s: Snapshot) => void>();
  private readonly connectionListeners = new Set<(up: boolean, reason?: DownReason) => void>();
  /** Dernier état de la connexion appris du transport ; `null` tant qu'il n'a rien dit. */
  private connected: boolean | null = null;
  /** Raison de la dernière perte, si elle est dite. */
  private downReason: DownReason | undefined = undefined;
  private readonly unsubscribe: (() => void)[];
  private down = false;
  private disposed = false;
  /** Plus grand numéro de session vu par un événement `session`. */
  private latestSession: SessionId | null = null;
  /** Plus grand numéro de session vu fermé (`closed`) ou en échec (`failed`). */
  private closedUpTo: SessionId | null = null;

  constructor(private readonly transport: Transport) {
    this.unsubscribe = [
      transport.onEvent((e) => this.handleEvent(e)),
      transport.onConnection((up, reason) => this.handleConnection(up, reason)),
    ];
  }

  /** Appel brut d'une méthode. */
  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>> {
    if (this.disposed) return Promise.reject(disposed());
    return this.transport.call(method, request);
  }

  /** Appel d'une méthode à `Answer` ; une réponse d'une autre session rejette `session_closed`. */
  async answer<M extends AnswerMethod>(method: M, request: Req<M>): Promise<AnswerValue<M>> {
    if (this.disposed) throw disposed();
    const session = sessionOf(request);
    const answer = (await this.transport.call(method, request)) as Answer<AnswerValue<M>>;
    if (answer.session !== session) {
      throw sessionClosed(session);
    }
    return answer.value;
  }

  /**
   * Appel d'une méthode à `Reply` : valeur prête, ou attente de la fin de la tâche puis
   * `job_result`. Abandon par `signal` : `cancel_job` si la réponse est différée, puis rejet
   * `AbortError` ; un résultat tardif est ignoré.
   */
  query<M extends ReplyMethod>(
    method: M,
    request: Req<M>,
    opts: QueryOptions = {},
  ): Promise<ReplyValue<M>> {
    const { signal } = opts;
    if (this.disposed) {
      return Promise.reject(disposed());
    }
    if (signal?.aborted === true) {
      return Promise.reject(abortError());
    }
    return new Promise<ReplyValue<M>>((resolve, reject) => {
      const onAbort = (): void => this.abort(q);
      const q: InFlight = {
        method,
        session: sessionOf(request),
        job: null,
        fetching: false,
        aborted: false,
        settled: false,
        resolve,
        reject,
        detach: () => signal?.removeEventListener("abort", onAbort),
      };
      this.inflight.add(q);
      signal?.addEventListener("abort", onAbort, { once: true });
      this.transport.call(method, request).then(
        (reply) => this.onReply(q, reply as Reply<unknown>),
        (e: unknown) => this.settle(q, { error: e }),
      );
    });
  }

  /**
   * Comme `query`, mais les lecteurs d'une même requête partagent un seul appel, en vol ou parmi les
   * dernières valeurs reçues. Réservé aux réponses définitives (`frame_data` : une image publiée ne
   * change plus) : une valeur appelée à changer resterait figée. Chaque lecteur a son `signal` ; la
   * lecture n'est annulée que si tous l'abandonnent. Remplacée dans le moteur (`cancelled`,
   * `unknown_job`), elle est relue une fois pour ses lecteurs restants. Un échec n'est pas gardé.
   * Rien n'est gardé d'une session close ou remplacée, ni au-delà d'une perte de connexion.
   */
  queryShared<M extends ReplyMethod>(
    method: M,
    request: Req<M>,
    opts: QueryOptions = {},
  ): Promise<ReplyValue<M>> {
    return this.readShared(method, request, opts, true);
  }

  /** `queryShared` ; `mayReread` : le lecteur n'a pas encore relu après une lecture remplacée. */
  private readShared<M extends ReplyMethod>(
    method: M,
    request: Req<M>,
    opts: QueryOptions,
    mayReread: boolean,
  ): Promise<ReplyValue<M>> {
    const { signal } = opts;
    if (this.disposed) return Promise.reject(disposed());
    if (signal?.aborted === true) return Promise.reject(abortError());
    const key = `${method} ${JSON.stringify(request)}`;
    const kept = this.sharedValues.get(key);
    if (kept !== undefined) return Promise.resolve(kept.value as ReplyValue<M>);
    return new Promise<ReplyValue<M>>((resolve, reject) => {
      const read = this.sharedReads.get(key) ?? this.startShared(key, method, request);
      const onAbort = (): void => {
        read.readers.delete(reader);
        reject(abortError());
        if (read.readers.size > 0) return;
        // Oubliée avant d'être annulée : un lecteur qui arrive ensuite lance la sienne.
        this.forgetShared(key, read);
        read.ctrl.abort();
      };
      const reader: SharedReader = {
        resolve,
        reject,
        reread: mayReread ? () => void this.readShared(method, request, opts, false).then(resolve, reject) : null,
        detach: () => signal?.removeEventListener("abort", onAbort),
      };
      read.readers.add(reader);
      signal?.addEventListener("abort", onAbort, { once: true });
    });
  }

  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null> {
    if (this.disposed) return Promise.reject(disposed());
    return this.transport.bytes(method, request);
  }

  /** Relit l'état : session, tâches de la session courante (s'il y en a une), journal. */
  async snapshot(): Promise<Snapshot> {
    if (this.disposed) throw disposed();
    const [session, lifecycle] = await Promise.all([
      this.transport.call("session", {}),
      this.transport.call("lifecycle", {}),
    ]);
    let jobs: Jobs | null = null;
    if (session.session !== null) {
      try {
        jobs = await this.answer("jobs", { session: session.session });
      } catch (e) {
        // Session fermée entre les deux appels : pas de tâches à relire.
        if (!(e instanceof EngineFailure)) throw e;
      }
    }
    return { session, jobs, lifecycle };
  }

  /** Les auditeurs entendent chaque événement après son traitement par le client. */
  onEvent(listener: (e: Event) => void): () => void {
    this.eventListeners.add(listener);
    return () => this.eventListeners.delete(listener);
  }

  /** État relu à chaque `resync` et à chaque reconnexion. */
  onSnapshot(listener: (s: Snapshot) => void): () => void {
    this.snapshotListeners.add(listener);
    return () => this.snapshotListeners.delete(listener);
  }

  /**
   * État de la connexion : l'auditeur apprend aussitôt le dernier état connu (s'il y en a un),
   * puis chaque changement. Une requête différée attend pendant une coupure (pas de rejet
   * artificiel) : la vue montre l'état de la connexion.
   */
  onConnection(listener: (up: boolean, reason?: DownReason) => void): () => void {
    this.connectionListeners.add(listener);
    if (this.connected !== null) listener(this.connected, this.downReason);
    return () => this.connectionListeners.delete(listener);
  }

  /**
   * Retente la connexion du transport (bouton de l'interface) ; vrai si elle est ouverte à la fin.
   * Faux sans rien tenter une fois le client fermé.
   */
  reconnect(): Promise<boolean> {
    if (this.disposed) return Promise.resolve(false);
    return this.transport.reconnect();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const off of this.unsubscribe) off();
    for (const q of [...this.inflight]) {
      this.settle(q, { error: disposed() });
    }
    this.sharedReads.clear();
    this.sharedValues.clear();
    this.eventListeners.clear();
    this.snapshotListeners.clear();
    this.connectionListeners.clear();
    this.transport.dispose();
  }

  /** Lance la lecture partagée `key` ; ses lecteurs sont ceux présents quand elle se règle. */
  private startShared<M extends ReplyMethod>(key: string, method: M, request: Req<M>): SharedRead {
    const read: SharedRead = { session: sessionOf(request), readers: new Set(), ctrl: new AbortController() };
    this.sharedReads.set(key, read);
    this.query(method, request, { signal: read.ctrl.signal }).then(
      (value) => {
        // Oubliée entre-temps (session close, connexion perdue) : rendue à ses lecteurs, jamais gardée.
        if (this.forgetShared(key, read) && !this.sessionGone(read.session)) this.keepShared(key, read.session, value);
        for (const reader of read.readers) {
          reader.detach();
          reader.resolve(value);
        }
      },
      (e: unknown) => {
        this.forgetShared(key, read);
        // Lecture remplacée dans le moteur par une autre image (pas rapides : la vue et le panneau
        // lisent tour à tour deux images) : ses lecteurs encore là (aucun n'a abandonné) relisent, le
        // premier la relance, les autres la rejoignent. Une seule relance par lecteur : remplacée de
        // nouveau, elle rend l'échec, sans aller-retour sans fin entre deux lectures.
        const replaced = replacedByEngine(e);
        for (const reader of read.readers) {
          reader.detach();
          if (replaced && reader.reread !== null) reader.reread();
          else reader.reject(e);
        }
      },
    );
    return read;
  }

  /** Oublie la lecture en vol `read` ; faux si elle l'était déjà (ou remplacée par une autre). */
  private forgetShared(key: string, read: SharedRead): boolean {
    return this.sharedReads.get(key) === read && this.sharedReads.delete(key);
  }

  private keepShared(key: string, session: SessionId, value: unknown): void {
    this.sharedValues.set(key, { session, value });
    if (this.sharedValues.size > SHARED_VALUES_KEPT) {
      const oldest = this.sharedValues.keys().next();
      if (oldest.done !== true) this.sharedValues.delete(oldest.value);
    }
  }

  /** Oublie les lectures et les valeurs partagées des sessions closes ou remplacées. */
  private dropGoneShared(): void {
    for (const shared of [this.sharedReads, this.sharedValues]) {
      for (const [key, { session }] of [...shared]) {
        if (this.sessionGone(session)) shared.delete(key);
      }
    }
  }

  private onReply(q: InFlight, reply: Reply<unknown>): void {
    if (reply.type === "deferred") {
      if (q.aborted) {
        this.cancel(reply.session, reply.job);
        return;
      }
      if (q.settled) {
        // Requête déjà réglée (session remplacée, client fermé…) : la tâche ne sert plus.
        if (!this.disposed && !this.sessionGone(reply.session)) {
          this.cancel(reply.session, reply.job);
        }
        return;
      }
      if (reply.session !== q.session) {
        this.settle(q, { error: sessionClosed(q.session) });
        return;
      }
      q.job = reply.job;
      this.byJob.set(reply.job, q);
      const done = this.finished.get(reply.job);
      if (done !== undefined && done.session === q.session) {
        this.finish(q, done);
      }
      return;
    }
    if (q.settled) return;
    if (reply.session !== q.session) {
      this.settle(q, { error: sessionClosed(q.session) });
      return;
    }
    this.settle(q, { value: reply.value });
  }

  /** Tâche finie : `cancelled` rejette, sinon `job_result` (qui rend l'erreur d'un échec). */
  private finish(q: InFlight, info: JobInfo): void {
    if (q.settled || q.fetching || q.job === null) return;
    if (info.state === "cancelled") {
      this.settle(q, { error: new EngineFailure({ type: "cancelled" }) });
      return;
    }
    q.fetching = true;
    const job = q.job;
    this.transport.call("job_result", { session: q.session, job }).then(
      (answer) => this.onJobResult(q, answer),
      (e: unknown) => this.settle(q, { error: e }),
    );
  }

  private onJobResult(q: InFlight, answer: Answer<JobResult>): void {
    if (q.settled) return;
    if (answer.session !== q.session) {
      this.settle(q, { error: sessionClosed(q.session) });
      return;
    }
    const result = answer.value;
    if (result.type !== q.method) {
      this.settle(q, {
        error: new TransportFailure(
          "bad_request",
          `job_result ${result.type} for ${q.method} (job ${String(q.job)})`,
        ),
      });
      return;
    }
    this.settle(q, { value: (result as { value?: unknown }).value });
  }

  private abort(q: InFlight): void {
    if (q.settled) return;
    q.aborted = true;
    // Résultat déjà demandé : la tâche est finie, rien à annuler.
    if (q.job !== null && !q.fetching) {
      this.cancel(q.session, q.job);
    }
    this.settle(q, { error: abortError() });
  }

  private cancel(session: SessionId, job: JobId): void {
    // Best effort : la tâche a pu finir ou la session se fermer entre-temps.
    this.transport.call("cancel_job", { session, job }).catch(() => undefined);
  }

  private settle(q: InFlight, outcome: { value: unknown } | { error: unknown }): void {
    if (q.settled) return;
    q.settled = true;
    this.inflight.delete(q);
    if (q.job !== null && this.byJob.get(q.job) === q) {
      this.byJob.delete(q.job);
    }
    q.detach();
    if ("error" in outcome) {
      q.reject(outcome.error);
    } else {
      q.resolve(outcome.value);
    }
  }

  private remember(info: JobInfo): void {
    this.finished.delete(info.job);
    this.finished.set(info.job, info);
    if (this.finished.size > FINISHED_JOBS_KEPT) {
      const oldest = this.finished.keys().next();
      if (oldest.done !== true) this.finished.delete(oldest.value);
    }
  }

  private handleEvent(e: Event): void {
    switch (e.type) {
      case "job":
        if (FINAL_STATES.has(e.job.state)) {
          this.remember(e.job);
          const q = this.byJob.get(e.job.job);
          if (q !== undefined && q.session === e.job.session) {
            this.finish(q, e.job);
          }
        }
        break;
      case "session":
        // Les événements et les réponses n'ont pas d'ordre garanti entre eux (pont) : un
        // événement tardif d'une session déjà remplacée ne touche pas aux sessions suivantes.
        // Les numéros de session croissent : une session plus récente clôt les précédentes.
        if (e.session !== null) {
          this.latestSession = Math.max(this.latestSession ?? e.session, e.session);
          if (e.state === "closed" || e.state === "failed") {
            this.closedUpTo = Math.max(this.closedUpTo ?? e.session, e.session);
          }
        }
        this.dropGoneShared();
        for (const q of [...this.inflight]) {
          if (this.sessionGone(q.session)) {
            this.settle(q, { error: sessionClosed(q.session) });
          }
        }
        break;
      case "resync":
        this.startResync();
        break;
      default:
        break;
    }
    notify(this.eventListeners, e);
  }

  /** Session close ou en échec, ou remplacée par une plus récente. */
  private sessionGone(session: SessionId): boolean {
    return (
      (this.closedUpTo !== null && session <= this.closedUpTo) ||
      (this.latestSession !== null && session < this.latestSession)
    );
  }

  private startResync(): void {
    this.resync().catch((e: unknown) => {
      console.error("engine client resync failed", e);
    });
  }

  private handleConnection(up: boolean, reason?: DownReason): void {
    this.connected = up;
    this.downReason = up ? undefined : reason;
    if (!up) {
      // Le moteur a pu être relancé : ses numéros de session recommencent, la même requête peut alors
      // viser un autre fichier. Les lecteurs déjà là gardent leur lecture, les suivants en lancent une.
      this.sharedReads.clear();
      this.sharedValues.clear();
    }
    for (const l of [...this.connectionListeners]) {
      try {
        l(up, this.downReason);
      } catch (e) {
        console.error("engine client listener failed", e);
      }
    }
    if (!up) {
      this.down = true;
    } else if (this.down) {
      this.down = false;
      this.startResync();
    }
  }

  /** Relit l'état et règle les requêtes différées dont la tâche est finie ou inconnue. */
  private async resync(): Promise<void> {
    let snap: Snapshot;
    try {
      snap = await this.snapshot();
    } catch (e) {
      // Connexion perdue pendant la relecture : la reconnexion relira.
      if (e instanceof TransportFailure) return;
      // Relecture refusée par le moteur : les requêtes différées dont la fin a pu être manquée
      // sont réglées en échec (jamais d'attente sans fin), avec l'erreur du moteur.
      for (const q of [...this.inflight]) {
        if (q.job !== null && !q.fetching) this.settle(q, { error: e });
      }
      throw e;
    }
    const current = snap.session;
    // Session relue : elle clôt les précédentes, et les siennes si elle est close ou en échec
    // (événements manqués pendant la coupure).
    if (current.session !== null) {
      this.latestSession = Math.max(this.latestSession ?? current.session, current.session);
      if (current.state === "closed" || current.state === "failed") {
        this.closedUpTo = Math.max(this.closedUpTo ?? current.session, current.session);
      }
    }
    this.dropGoneShared();
    for (const q of [...this.inflight]) {
      if (this.sessionGone(q.session)) this.settle(q, { error: sessionClosed(q.session) });
    }
    for (const info of snap.jobs?.jobs ?? []) {
      if (FINAL_STATES.has(info.state)) this.remember(info);
    }
    for (const q of [...this.inflight]) {
      if (q.job === null || q.fetching) continue;
      if (current.session !== q.session || current.state === "closed") {
        this.settle(q, { error: sessionClosed(q.session) });
        continue;
      }
      if (snap.jobs === null) continue;
      const info = snap.jobs.jobs.find((j) => j.job === q.job);
      if (info === undefined) {
        const error: ApiError = { type: "unknown_job", job: q.job };
        this.settle(q, { error: new EngineFailure(error) });
      } else if (FINAL_STATES.has(info.state)) {
        this.finish(q, info);
      }
    }
    notify(this.snapshotListeners, snap);
  }
}
