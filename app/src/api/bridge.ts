// Transport du pont local `ma-bridge` (M6a) : appels et événements par WebSocket (`ws`, jeton
// passé en sous-protocole `ma-token.<jeton>`, jamais dans l'URL), octets et services de l'hôte
// par HTTP (`bytes/…`, `host/…`, en-tête `x-ma-token`). Ces chemins sont relatifs à la base de
// l'application (`<origine>/media-analyzer/`, voir `bridgeBase`). Le jeton est facultatif (binaire
// installé, jeton désactivé par défaut) : `connectBridge` lit d'abord `host/info` (avec le jeton
// s'il est connu) et ne l'envoie ensuite que si le pont en exige un ; sans jeton, le WebSocket ne
// propose que `ma-bridge` (et `ma-prev.<conn>` en reconnexion automatique), sans en-tête
// `x-ma-token`.
//
// Protocole : appel `{ id, method, request }` ; réponse `{ id, ok }`, `{ id, error: ApiError }` ou
// `{ id, bridge_error: { kind, detail } }` ; événement `{ event }`. Une connexion qui échoue (pont
// pas encore à l'écoute) est réessayée un nombre borné de fois. Une connexion perdue (ou fermée
// par le pont : appel qui panique, file sortante pleine) rejette chaque appel en cours
// `disconnected` ; `reconnect()` (bouton de l'interface, `online`, `visibilitychange`) retente, et
// `autoReconnect()` la fait retenter seule après une perte, avec une attente croissante entre deux
// séries de tentatives. Une connexion n'est ouverte qu'au salut du pont `{ hello: { conn } }`, qui
// dit son identifiant. Le pont ne sert qu'un client, le dernier connecté : un autre onglet qui se
// connecte prend la main, et celui-ci est fermé avec `TAKEN_OVER` ; il le dit (`taken-over`) et ne
// se reconnecte plus de lui-même (ni délai, ni `online`, ni `visibilitychange`), seulement par
// `reconnect()` demandé par l'interface (« Reprendre ici »), qui reprend la main à son tour. Sans
// dépendre de cette trame : une reconnexion automatique présente l'identifiant de la connexion
// précédente (sous-protocole `ma-prev.<conn>`) ; si un autre onglet l'a remplacée, le pont ferme la
// nouvelle avec `TAKEN_OVER` avant tout salut, et l'onglet passe de même à `taken-over`.
import type { ApiError, Event } from "@contract";
import { EngineFailure, TransportFailure, type TransportFailureKind } from "./errors";
import type {
  ByteMethod,
  ByteReq,
  DownReason,
  FileStat,
  Host,
  HostInfo,
  ListResult,
  Method,
  PathEntry,
  Req,
  Res,
  Transport,
} from "./types";

/** Clé du jeton dans le stockage de session de l'onglet. */
const TOKEN_KEY = "ma-bridge-token";
/** Sous-protocoles proposés à l'ouverture du WebSocket : celui du pont, puis celui du jeton. */
const WS_PROTOCOL = "ma-bridge";
const WS_TOKEN_PREFIX = "ma-token.";
/** Sous-protocole de l'identifiant de la connexion précédente (reconnexion automatique). */
const WS_PREV_PREFIX = "ma-prev.";
/** En-tête du jeton des routes HTTP du pont. */
const TOKEN_HEADER = "x-ma-token";
/**
 * En-tête exigé par le pont sur `bytes/…` et `host/…` : une page d'un autre site ne peut pas le
 * poser (requête préalable CORS refusée), elle ne peut donc pas sonder les fichiers locaux.
 */
const CLIENT_HEADER = "x-ma-client";
/** Tentatives d'ouverture du WebSocket par connexion ou reconnexion. */
const MAX_ATTEMPTS = 8;
/** Attente avant la tentative suivante : doublée à chaque échec, plafonnée. */
const FIRST_RETRY_MS = 100;
const MAX_RETRY_MS = 2000;
/** Attente maximale entre deux séries de tentatives automatiques (`autoReconnect`). */
const MAX_AUTO_RETRY_MS = 30_000;
/** Code de fermeture du pont quand un autre client prend la main (raison `taken-over`). */
const TAKEN_OVER = 4001;

/**
 * Base des appels au pont : l'origine de la page et la base de la construction (`base` de Vite,
 * `import.meta.env.BASE_URL` : `/media-analyzer/`), quel que soit le chemin de la page.
 */
export function bridgeBase(href: string, basePath: string): URL {
  return new URL(basePath, href);
}

/**
 * Jeton du pont : `?token=` de l'URL (imprimée par `cargo xtask ui serve`), mis en stockage de
 * session et retiré de l'URL (historique remplacé) ; sinon celui du stockage (rechargement).
 */
export function readToken(loc: Location, hist: History, store: Storage): string | null {
  const params = new URLSearchParams(loc.search);
  const token = params.get("token");
  if (token === null || token === "") {
    return store.getItem(TOKEN_KEY);
  }
  store.setItem(TOKEN_KEY, token);
  params.delete("token");
  const rest = params.toString();
  hist.replaceState(hist.state, "", `${loc.pathname}${rest === "" ? "" : `?${rest}`}${loc.hash}`);
  return token;
}

interface Pending {
  resolve(v: unknown): void;
  reject(e: unknown): void;
}

type ServerMsg =
  | { id: number; ok: unknown }
  | { id: number; error: ApiError }
  | { id: number; bridge_error: { kind: TransportFailureKind; detail: string } }
  | { event: Event };

function disconnected(detail: string): TransportFailure {
  return new TransportFailure("disconnected", detail);
}

/**
 * Échec décrit par un corps d'erreur du pont (ou de `frame://`) : `ApiError` (clé `type`) ou
 * `{ kind, detail }` ; `null` si le corps n'est ni l'un ni l'autre.
 */
export function bodyFailure(body: unknown): EngineFailure | TransportFailure | null {
  if (!isObject(body)) return null;
  if (typeof body["type"] === "string") return new EngineFailure(body as unknown as ApiError);
  if (typeof body["kind"] === "string") {
    const detail = typeof body["detail"] === "string" ? body["detail"] : body["kind"];
    return new TransportFailure(transportKind(body["kind"]), detail);
  }
  return null;
}

/**
 * Genres d'échec du transport qu'un pont ou l'application peuvent envoyer. Ni `mock_miss` (propre au
 * mock : cette chaîne ne doit pas entrer dans la construction servie, voir `i18n/errors.ts`), ni
 * `missing` et `denied` de l'application (propres à `host_list`, lus par `list` avant tout autre
 * lecture d'échec).
 */
const KINDS: ReadonlySet<string> = new Set<TransportFailureKind>([
  "disconnected",
  "token",
  "unknown_method",
  "bad_request",
  "bytes_method",
  "http",
  "other",
]);

/** Genre reçu, `other` s'il n'est pas l'un de ceux attendus. */
export function transportKind(kind: string): TransportFailureKind {
  return KINDS.has(kind) ? (kind as TransportFailureKind) : "other";
}

/**
 * Échec d'un appel : `{ error: ApiError }` (moteur) ou `{ bridge_error: { kind, detail } }`
 * (transport), formes des réponses du WebSocket du pont et de `engine_call` de l'application ;
 * `null` si `msg` n'en est pas une (corps vérifié : une `ApiError` est un objet à `type` textuel,
 * une erreur du transport un objet à `kind` textuel, de genre connu, sinon `other`).
 */
export function callFailure(msg: unknown): EngineFailure | TransportFailure | null {
  if (!isObject(msg)) return null;
  if ("error" in msg) {
    const f = isObject(msg["error"]) ? bodyFailure(msg["error"]) : null;
    return f instanceof EngineFailure ? f : null;
  }
  if ("bridge_error" in msg) {
    const f = isObject(msg["bridge_error"]) ? bodyFailure(msg["bridge_error"]) : null;
    return f instanceof TransportFailure ? f : null;
  }
  return null;
}

/** Lève l'échec rendu par une route HTTP du pont (409 : `ApiError`, 400 : `BridgeError`). */
async function httpFailure(res: Response): Promise<never> {
  if (res.status === 409 || res.status === 400) {
    const body: unknown = await res.json().catch(() => null);
    const failure = bodyFailure(body);
    if (failure instanceof EngineFailure && res.status === 409) throw failure;
    if (failure instanceof TransportFailure && res.status === 400) throw failure;
  }
  // Corps absent ou illisible : échec HTTP brut.
  throw new TransportFailure("http", `${res.status} ${res.statusText}`, res.status);
}

/** Identifiant de connexion du salut du pont `{ hello: { conn } }` ; `null` si `data` n'en est pas un. */
function helloConn(data: unknown): string | null {
  if (typeof data !== "string") return null;
  try {
    const v: unknown = JSON.parse(data);
    if (isObject(v) && isObject(v["hello"]) && typeof v["hello"]["conn"] === "string") return v["hello"]["conn"];
  } catch {
    return null;
  }
  return null;
}

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/**
 * Requête (`GET` par défaut) sur une route du pont (`path` relatif à `base`), avec le jeton s'il y
 * en a un ; une erreur réseau rejette `disconnected`.
 */
async function get(
  fetchImpl: typeof fetch,
  base: URL,
  path: string,
  token: string | null,
  method?: "POST",
): Promise<Response> {
  const headers: Record<string, string> = { [CLIENT_HEADER]: "1" };
  if (token !== null) headers[TOKEN_HEADER] = token;
  try {
    return await fetchImpl(new URL(path, base).href, method === undefined ? { headers } : { method, headers });
  } catch (e) {
    throw disconnected(e instanceof Error ? e.message : String(e));
  }
}

/** Chemin de la route d'octets d'une méthode (`bytes/<méthode>/<segments>`, relatif à la base). */
function bytesPath<B extends ByteMethod>(method: B, request: ByteReq<B>): string {
  switch (method) {
    case "frame_pixels": {
      const r = request as ByteReq<"frame_pixels">;
      return `bytes/frame_pixels/${r.session}/${r.ticket}`;
    }
    case "syntax_bytes": {
      const r = request as ByteReq<"syntax_bytes">;
      return `bytes/syntax_bytes/${r.session}/${r.video}/${r.decode_idx}`;
    }
    default: {
      const never: never = method;
      throw new TransportFailure("bytes_method", String(never));
    }
  }
}

export class BridgeTransport implements Transport {
  private socket: WebSocket | null = null;
  private up = false;
  /** Ouverture en cours (connexion ou reconnexion), partagée par les appels de `reconnect`. */
  private opening: Promise<boolean> | null = null;
  private disposed = false;
  private nextId = 1;
  private readonly pending = new Map<number, Pending>();
  private readonly events = new Set<(e: Event) => void>();
  private readonly connection = new Set<(up: boolean, reason?: DownReason) => void>();
  private readonly cleanups: (() => void)[] = [];
  /** Un autre onglet a pris la main : plus de reconnexion automatique jusqu'à `reconnect()`. */
  private takenOver = false;
  /** Identifiant de la dernière connexion ouverte (salut du pont), présenté en reconnexion automatique. */
  private conn: string | null = null;
  /** Une tentative en cours a été demandée par l'interface (voir `retry`). */
  private explicit = false;
  /** Reconnexion automatique demandée (`autoReconnect`). */
  private auto = false;
  /** Attente avant la prochaine série automatique : doublée à chaque série en échec. */
  private autoWait = FIRST_RETRY_MS;
  private autoTimer: ReturnType<typeof setTimeout> | null = null;

  private constructor(
    private readonly wsUrl: string,
    private readonly base: URL,
    /** `null` : le pont n'exige pas de jeton. */
    private readonly token: string | null,
    private readonly WebSocketImpl: typeof WebSocket,
    private readonly fetchImpl: typeof fetch,
  ) {}

  /** Ouvre la connexion au pont ; rejette `disconnected` si elle reste refusée. */
  static async connect(opts: {
    base: URL;
    /** `null` : le pont n'exige pas de jeton (aucun n'est envoyé). */
    token: string | null;
    WebSocketImpl?: typeof WebSocket;
    fetchImpl?: typeof fetch;
  }): Promise<BridgeTransport> {
    const url = new URL("ws", opts.base);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const t = new BridgeTransport(
      url.href,
      opts.base,
      opts.token,
      opts.WebSocketImpl ?? WebSocket,
      opts.fetchImpl ?? ((input, init) => fetch(input, init)),
    );
    if (!(await t.open(null))) {
      t.dispose();
      throw disconnected("connexion au pont refusée");
    }
    return t;
  }

  /**
   * Retente la connexion si elle est perdue (une tentative en cours est partagée) ; à appeler par
   * l'interface (bouton) ou sur `online` et `visibilitychange`. Rend vrai si la connexion est
   * ouverte au bout des tentatives. Après une prise de main par un autre onglet, seule l'interface
   * l'appelle (« Reprendre ici ») : la main revient à cet onglet.
   */
  reconnect(): Promise<boolean> {
    return this.retry(false);
  }

  /**
   * Tentative partagée : demandée par l'interface (`automatic` faux : sans identifiant précédent,
   * elle prend la main) ou automatique (délai, `online`, `visibilitychange` : elle présente la
   * connexion précédente, et le pont la refuse si un autre onglet a pris la main).
   */
  private retry(automatic: boolean): Promise<boolean> {
    if (this.disposed) return Promise.resolve(false);
    if (this.up) return Promise.resolve(true);
    if (automatic && this.takenOver) return Promise.resolve(false);
    if (!automatic) {
      // Prise de main demandée : si elle échoue (pont absent), les reconnexions automatiques
      // reprennent sans connexion précédente, et prennent la main à leur tour.
      this.takenOver = false;
      this.conn = null;
      this.explicit = true;
    }
    this.opening ??= this.open(automatic ? this.conn : null)
      .then((ok) => {
        const asked = this.explicit;
        this.explicit = false;
        if (!ok && asked) this.scheduleAuto();
        return ok;
      })
      .finally(() => {
        this.opening = null;
      });
    return this.opening;
  }

  /**
   * Après une perte de la connexion (pont redémarré, connexion fermée par le pont), retente seule :
   * une série de tentatives après `FIRST_RETRY_MS`, puis, tant qu'elle échoue, une nouvelle série
   * après une attente doublée à chaque fois (plafonnée à `MAX_AUTO_RETRY_MS`) ; l'attente revient
   * au minimum à chaque connexion ouverte.
   */
  autoReconnect(): void {
    this.auto = true;
  }

  private scheduleAuto(): void {
    if (!this.auto || this.disposed || this.up || this.takenOver || this.autoTimer !== null) return;
    const wait = this.autoWait;
    this.autoWait = Math.min(this.autoWait * 2, MAX_AUTO_RETRY_MS);
    this.autoTimer = setTimeout(() => {
      this.autoTimer = null;
      void this.retry(true).then((ok) => {
        if (ok) this.autoWait = FIRST_RETRY_MS;
        else this.scheduleAuto();
      });
    }, wait);
  }

  /** Retente la connexion sur `online` et quand la page redevient visible (sauf prise de main). */
  watchWake(win: Window, doc: Document): void {
    const wake = (): void => {
      if (doc.visibilityState === "visible") void this.retry(true);
    };
    win.addEventListener("online", wake);
    doc.addEventListener("visibilitychange", wake);
    this.cleanups.push(() => {
      win.removeEventListener("online", wake);
      doc.removeEventListener("visibilitychange", wake);
    });
  }

  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>> {
    const socket = this.socket;
    if (this.disposed || !this.up || socket === null) {
      return Promise.reject(disconnected("pont non connecté"));
    }
    const id = this.nextId++;
    return new Promise<Res<M>>((resolve, reject) => {
      this.pending.set(id, { resolve: (v) => resolve(v as Res<M>), reject });
      socket.send(JSON.stringify({ id, method, request }));
    });
  }

  async bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null> {
    const res = await get(this.fetchImpl, this.base, bytesPath(method, request), this.token);
    if (res.status === 204) return null;
    if (res.ok) return res.arrayBuffer();
    return httpFailure(res);
  }

  onEvent(listener: (e: Event) => void): () => void {
    this.events.add(listener);
    return () => this.events.delete(listener);
  }

  /** L'auditeur apprend aussitôt l'état courant, puis chaque changement. */
  onConnection(listener: (up: boolean, reason?: DownReason) => void): () => void {
    this.connection.add(listener);
    if (this.takenOver) listener(false, "taken-over");
    else listener(this.up);
    return () => this.connection.delete(listener);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (this.autoTimer !== null) clearTimeout(this.autoTimer);
    this.autoTimer = null;
    for (const c of this.cleanups.splice(0)) c();
    this.rejectPending("transport fermé");
    this.socket?.close();
    this.socket = null;
    this.up = false;
    this.events.clear();
    this.connection.clear();
  }

  /**
   * Tentatives d'ouverture, chacune après la fermeture de la précédente ; vrai si ouvert. `prev` :
   * identifiant de la connexion précédente, présenté au pont (reconnexion automatique).
   */
  private async open(prev: string | null): Promise<boolean> {
    let wait = FIRST_RETRY_MS;
    for (let attempt = 1; attempt <= MAX_ATTEMPTS && !this.disposed; attempt++) {
      if (await this.attempt(prev)) return true;
      if (attempt === MAX_ATTEMPTS || this.disposed || this.takenOver) break;
      await new Promise((r) => setTimeout(r, wait));
      wait = Math.min(wait * 2, MAX_RETRY_MS);
    }
    return false;
  }

  /**
   * Une tentative : vrai au salut du pont (connexion ouverte), faux à la fermeture (pont absent,
   * refus ; une fermeture `TAKEN_OVER` avant le salut dit qu'un autre onglet a pris la main).
   */
  private attempt(prev: string | null): Promise<boolean> {
    return new Promise((resolve) => {
      const protocols = [WS_PROTOCOL];
      if (this.token !== null) protocols.push(`${WS_TOKEN_PREFIX}${this.token}`);
      if (prev !== null) protocols.push(`${WS_PREV_PREFIX}${prev}`);
      const socket = new this.WebSocketImpl(this.wsUrl, protocols);
      let opened = false;
      socket.addEventListener("open", () => {
        if (this.disposed) {
          socket.close();
          resolve(false);
        }
      });
      socket.addEventListener("message", (m: MessageEvent) => {
        if (opened) {
          this.handleMessage(m);
          return;
        }
        const conn = helloConn(m.data);
        if (conn === null) {
          console.error("bridge greeting expected", m.data);
          socket.close();
          return;
        }
        if (this.disposed) {
          socket.close();
          resolve(false);
          return;
        }
        opened = true;
        this.conn = conn;
        this.socket = socket;
        this.setUp(true);
        resolve(true);
      });
      socket.addEventListener("close", (ev: CloseEvent) => {
        if (!opened) {
          if (ev.code === TAKEN_OVER && !this.disposed) this.lostToOtherTab();
          resolve(false);
          return;
        }
        if (this.socket === socket && !this.disposed) {
          this.socket = null;
          if (ev.code === TAKEN_OVER) {
            this.lostToOtherTab();
            return;
          }
          this.rejectPending("connexion au pont perdue");
          this.setUp(false);
          this.scheduleAuto();
        }
      });
    });
  }

  /** Un autre onglet a la main : appels en cours rejetés, état `taken-over` dit (une seule fois). */
  private lostToOtherTab(): void {
    if (this.takenOver) return;
    this.takenOver = true;
    this.rejectPending("un autre onglet a pris la main sur le pont");
    // Dit même si la connexion était déjà perdue (reconnexion automatique refusée).
    this.up = false;
    this.emit(false, "taken-over");
  }

  private setUp(up: boolean, reason?: DownReason): void {
    if (this.up === up) return;
    this.up = up;
    this.emit(up, reason);
  }

  private emit(up: boolean, reason?: DownReason): void {
    for (const l of [...this.connection]) {
      try {
        l(up, reason);
      } catch (e) {
        console.error("bridge connection listener failed", e);
      }
    }
  }

  private rejectPending(detail: string): void {
    const pending = [...this.pending.values()];
    this.pending.clear();
    for (const p of pending) p.reject(disconnected(detail));
  }

  private handleMessage(m: MessageEvent): void {
    if (typeof m.data !== "string") return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(m.data);
    } catch (e) {
      console.error("bridge message is not JSON", e);
      return;
    }
    // `null`, nombre, tableau… : pas un message du pont, ignoré.
    if (!isObject(parsed) || !("event" in parsed || typeof parsed["id"] === "number")) {
      console.error("bridge message ignored", parsed);
      return;
    }
    const msg = parsed as unknown as ServerMsg;
    if ("event" in msg) {
      for (const l of [...this.events]) {
        try {
          l(msg.event);
        } catch (e) {
          console.error("bridge event listener failed", e);
        }
      }
      return;
    }
    const p = this.pending.get(msg.id);
    if (p === undefined) return;
    this.pending.delete(msg.id);
    if ("ok" in msg) {
      p.resolve(msg.ok);
    } else {
      p.reject(callFailure(msg) ?? new TransportFailure("bad_request", "réponse du pont illisible"));
    }
  }
}

export const MODES: ReadonlySet<string> = new Set<HostInfo["mode"]>(["foreground", "serve", "dev", "window"]);

/** `HostInfo` lu dans le corps de `host/info` ; `null` s'il n'en est pas un. */
export function hostInfo(body: unknown): HostInfo | null {
  if (!isObject(body)) return null;
  const { version, mode, token } = body;
  if (typeof version !== "string" || typeof mode !== "string" || !MODES.has(mode) || typeof token !== "boolean") {
    return null;
  }
  return { version, mode: mode as HostInfo["mode"], token };
}

/**
 * Services de l'hôte du pont : `host/stat`, `host/complete`, `host/list`, `host/home`, `host/info`
 * et `host/quit` (relatifs à `base`) ; `token` : `null` si le pont n'en exige pas (ou s'il n'est
 * pas connu, pour lire `host/info`).
 */
export function bridgeHost(
  base: URL,
  token: string | null,
  fetchImpl?: typeof fetch,
  /**
   * Lancement déjà lu (`connectBridge`) : rendu par le premier `info()` sans nouvelle requête ; les
   * suivants (relecture après une reconnexion, pont peut-être relancé) interrogent le pont.
   */
  known?: HostInfo,
): Host {
  const f = fetchImpl ?? ((input, init) => fetch(input, init));
  let first = known;
  return {
    kind: "bridge",
    canDropFiles: false,
    async stat(path: string): Promise<FileStat | null> {
      // Le pont ne sert que les chemins absolus (400 sinon) : un chemin relatif n'existe pas ici.
      if (!path.startsWith("/")) return null;
      const res = await get(f, base, `host/stat?${new URLSearchParams({ path })}`, token);
      if (res.status === 404) return null;
      if (!res.ok) return httpFailure(res);
      const s = (await res.json()) as { is_file: boolean; size: number; modified_ms: number };
      return { isFile: s.is_file, size: s.size, modifiedMs: s.modified_ms };
    },
    async complete(prefix: string): Promise<PathEntry[]> {
      // Saisie relative : rien à proposer (le pont refuse les préfixes relatifs).
      if (!prefix.startsWith("/")) return [];
      const res = await get(f, base, `host/complete?${new URLSearchParams({ prefix })}`, token);
      if (!res.ok) return httpFailure(res);
      const body = (await res.json()) as { entries: { name: string; is_dir: boolean }[] };
      return body.entries.map((e) => ({ name: e.name, isDir: e.is_dir }));
    },
    async list(dir: string): Promise<ListResult> {
      const res = await get(f, base, `host/list?${new URLSearchParams({ dir })}`, token);
      if (res.status === 404) return { ok: false, reason: "missing" };
      if (res.status === 403) return { ok: false, reason: "denied" };
      if (!res.ok) return httpFailure(res);
      const body = (await res.json()) as {
        entries: {
          name: string;
          is_dir: boolean;
          size: number | null;
          modified_ms: number | null;
        }[];
        truncated: boolean;
      };
      return {
        ok: true,
        listing: {
          entries: body.entries.map((e) => ({
            name: e.name,
            isDir: e.is_dir,
            size: e.size,
            modifiedMs: e.modified_ms,
          })),
          truncated: body.truncated,
        },
      };
    },
    async home(): Promise<string | null> {
      const res = await get(f, base, "host/home", token);
      if (res.status === 404) return null;
      if (!res.ok) return httpFailure(res);
      return ((await res.json()) as { path: string }).path;
    },
    async info(): Promise<HostInfo> {
      if (first !== undefined) {
        const info = first;
        first = undefined;
        return { ...info };
      }
      const res = await get(f, base, "host/info", token);
      if (!res.ok) return httpFailure(res);
      const info = hostInfo(await res.json().catch(() => null));
      if (info === null) throw new TransportFailure("http", "host/info illisible");
      return info;
    },
    async quit(): Promise<void> {
      const res = await get(f, base, "host/quit", token, "POST");
      if (res.status !== 202) return httpFailure(res);
    },
  };
}

/**
 * `host/info`, retenté comme l'ouverture du WebSocket tant que le pont n'est pas joignable (erreur
 * réseau : `MAX_ATTEMPTS` tentatives, attente doublée de `FIRST_RETRY_MS` à `MAX_RETRY_MS`) ; une
 * réponse HTTP, même en échec, n'est pas retentée.
 */
async function readInfo(host: Host): Promise<HostInfo> {
  let wait = FIRST_RETRY_MS;
  for (let attempt = 1; ; attempt++) {
    try {
      return await host.info();
    } catch (e) {
      const unreachable = e instanceof TransportFailure && e.kind === "disconnected";
      if (!unreachable || attempt === MAX_ATTEMPTS) throw e;
    }
    await new Promise((r) => setTimeout(r, wait));
    wait = Math.min(wait * 2, MAX_RETRY_MS);
  }
}

/** Détail technique d'un jeton absent ou refusé (le texte montré est `err-transport-token`). */
const TOKEN_HINT = "jeton du pont absent ou refusé : URL imprimée au lancement, ou media-analyzer url --with-token";

/**
 * Connexion au pont : lit `host/info` (avec `token` s'il est connu ; retenté tant que le pont n'est
 * pas joignable, voir `readInfo`), puis ouvre le transport avec le jeton si le pont en exige un,
 * sans sinon (un jeton gardé d'un ancien favori n'est plus envoyé). L'hôte rendu garde ce
 * lancement pour son premier `info()` (sans nouvelle requête), puis relit `host/info`. Rejette `token` si le pont exige un jeton inconnu
 * ou refuse celui donné.
 */
export async function connectBridge(opts: {
  base: URL;
  token: string | null;
  WebSocketImpl?: typeof WebSocket;
  fetchImpl?: typeof fetch;
}): Promise<{ transport: BridgeTransport; host: Host; info: HostInfo }> {
  let info: HostInfo;
  try {
    info = await readInfo(bridgeHost(opts.base, opts.token, opts.fetchImpl));
  } catch (e) {
    if (e instanceof TransportFailure && e.status === 401) {
      throw new TransportFailure("token", TOKEN_HINT, 401);
    }
    throw e;
  }
  if (info.token && opts.token === null) {
    throw new TransportFailure("token", TOKEN_HINT);
  }
  const token = info.token ? opts.token : null;
  const transport = await BridgeTransport.connect({
    base: opts.base,
    token,
    ...(opts.WebSocketImpl === undefined ? {} : { WebSocketImpl: opts.WebSocketImpl }),
    ...(opts.fetchImpl === undefined ? {} : { fetchImpl: opts.fetchImpl }),
  });
  return { transport, host: bridgeHost(opts.base, token, opts.fetchImpl, info), info };
}
