// Transport de l'application à fenêtre (M6b) : appels par `invoke("engine_call")`, octets par le
// protocole `frame://localhost/<méthode>?q=<requête JSON>` (toujours 200 ; l'état est dans
// `x-ma-status` : `ok`, `not-ready` ou `error`, car WebKitGTK rend toute autre réponse d'un
// protocole maison en `TypeError: Load failed`), événements du moteur par `ma-engine` et services
// de l'hôte par les commandes `host_*`. Les erreurs ont les formes du pont (`bridge.ts`, dont les
// règles de lecture sont reprises). Pas de connexion à perdre : `onConnection` dit `true` une fois.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Event } from "@contract";
import { MODES, bodyFailure, callFailure, hostInfo } from "./bridge";
import { TransportFailure, type TransportFailureKind } from "./errors";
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

/** Événement du moteur relayé par l'application (charge : l'`Event` du contrat). */
const ENGINE_EVENT = "ma-engine";
/** En-tête de l'état d'une réponse de `frame://`. */
const STATUS_HEADER = "x-ma-status";

/**
 * Genres que l'application envoie en `{ kind, detail }`. Ni `mock_miss` (propre au mock : cette
 * chaîne ne doit pas entrer dans la construction servie, voir `i18n/errors.ts`), ni `missing` et
 * `denied` (propres à `host_list`, lus par `list` avant `hostFailure`) : ils deviennent `other`.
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

/** `true` dans la fenêtre de l'application (le moteur injecte `__TAURI_INTERNALS__`). */
export function isTauri(win: Window): boolean {
  return "__TAURI_INTERNALS__" in win;
}

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** Échec d'un service de l'hôte (`{ kind, detail }`) ; tout autre rejet est un échec `other`. */
function hostFailure(e: unknown): TransportFailure {
  if (isObject(e) && typeof e["kind"] === "string") {
    const kind = KINDS.has(e["kind"]) ? (e["kind"] as TransportFailureKind) : "other";
    return new TransportFailure(kind, typeof e["detail"] === "string" ? e["detail"] : String(e["kind"]));
  }
  return new TransportFailure("other", e instanceof Error ? e.message : String(e));
}

/** `invoke` d'un service de l'hôte, ses échecs en `TransportFailure`. */
async function hostCall<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw hostFailure(e);
  }
}

export class TauriTransport implements Transport {
  private readonly events = new Set<(e: Event) => void>();
  private unlisten: Promise<UnlistenFn> | null = null;
  private disposed = false;

  async call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>> {
    try {
      return await invoke<Res<M>>("engine_call", { method, request });
    } catch (e) {
      throw callFailure(e) ?? hostFailure(e);
    }
  }

  async bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null> {
    const url = `frame://localhost/${method}?q=${encodeURIComponent(JSON.stringify(request))}`;
    let res: Response;
    try {
      res = await fetch(url);
    } catch (e) {
      throw new TransportFailure("other", e instanceof Error ? e.message : String(e));
    }
    switch (res.headers.get(STATUS_HEADER)) {
      case "ok":
        return res.arrayBuffer();
      case "not-ready":
        return null;
      case "error": {
        const body: unknown = await res.json().catch(() => null);
        throw bodyFailure(body) ?? new TransportFailure("other", "erreur de frame:// illisible");
      }
      default:
        throw new TransportFailure("other", `réponse de frame:// sans état (${res.status})`);
    }
  }

  onEvent(listener: (e: Event) => void): () => void {
    this.events.add(listener);
    // Un seul abonnement à l'événement de l'application, pris au premier auditeur.
    this.unlisten ??= listen<Event>(ENGINE_EVENT, (m) => {
      for (const l of [...this.events]) {
        try {
          l(m.payload);
        } catch (e) {
          console.error("engine event listener failed", e);
        }
      }
    });
    if (this.disposed) void this.release();
    return () => this.events.delete(listener);
  }

  /** Pas de connexion à perdre : l'auditeur apprend `true`, une fois. */
  onConnection(listener: (up: boolean, reason?: DownReason) => void): () => void {
    listener(true);
    return () => undefined;
  }

  reconnect(): Promise<boolean> {
    return Promise.resolve(true);
  }

  dispose(): void {
    this.disposed = true;
    this.events.clear();
    void this.release();
  }

  private async release(): Promise<void> {
    const u = this.unlisten;
    this.unlisten = null;
    if (u !== null) (await u)();
  }
}

/** Services de l'hôte de l'application (commandes `host_*`). */
export function tauriHost(): Host {
  return {
    kind: "tauri",
    canDropFiles: true,
    async stat(path: string): Promise<FileStat | null> {
      // Les commandes refusent les chemins relatifs : un chemin relatif n'existe pas ici.
      if (!path.startsWith("/")) return null;
      const s = await hostCall<{ is_file: boolean; size: number; modified_ms: number } | null>("host_stat", { path });
      return s === null ? null : { isFile: s.is_file, size: s.size, modifiedMs: s.modified_ms };
    },
    async complete(prefix: string): Promise<PathEntry[]> {
      if (!prefix.startsWith("/")) return [];
      const entries = await hostCall<{ name: string; is_dir: boolean }[]>("host_complete", { prefix });
      return entries.map((e) => ({ name: e.name, isDir: e.is_dir }));
    },
    async list(dir: string): Promise<ListResult> {
      let body: {
        entries: { name: string; is_dir: boolean; size: number | null; modified_ms: number | null }[];
        truncated: boolean;
      };
      try {
        body = await invoke("host_list", { dir });
      } catch (e) {
        if (isObject(e) && (e["kind"] === "missing" || e["kind"] === "denied")) {
          return { ok: false, reason: e["kind"] };
        }
        throw hostFailure(e);
      }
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
    home(): Promise<string | null> {
      return hostCall<string | null>("host_home");
    },
    async info(): Promise<HostInfo> {
      const info = hostInfo(await hostCall<unknown>("host_info"));
      if (info === null || !MODES.has(info.mode)) throw new TransportFailure("other", "host_info illisible");
      return info;
    },
    async quit(): Promise<void> {
      await hostCall<void>("host_quit");
    },
  };
}

/** Noms des filtres du dialogue d'ouverture natif, dans la langue de l'interface. */
export interface DialogLabels {
  known: string;
  all: string;
}

/** Dialogue d'ouverture natif ; `null` s'il est annulé. */
export function pickFile(labels: DialogLabels): Promise<string | null> {
  return hostCall<string | null>("open_dialog", { known: labels.known, all: labels.all });
}

/** Fichier à ouvrir au démarrage (passé à la commande, ou reçu d'une 2e commande avant l'abonnement). */
export function takeInitialPath(): Promise<string | null> {
  return hostCall<string | null>("take_initial_path");
}

/** Événements de fichiers de la fenêtre. */
export interface FileEvents {
  /** `ma-open-path` : fichier reçu d'une 2e commande. */
  openPath: (path: string) => void;
  /** `ma-drop` : fichiers déposés. */
  drop: (paths: string[]) => void;
  /** `ma-drag` : des fichiers survolent la fenêtre (`true`) ou l'ont quittée. */
  drag: (over: boolean) => void;
}

/** Abonnement aux événements de fichiers ; résolu une fois les trois abonnements pris. */
export async function listenFiles(on: FileEvents): Promise<() => void> {
  const offs = await Promise.all([
    listen<{ path: string }>("ma-open-path", (m) => on.openPath(m.payload.path)),
    listen<{ paths: string[] }>("ma-drop", (m) => on.drop(m.payload.paths)),
    listen<{ over: boolean }>("ma-drag", (m) => on.drag(m.payload.over)),
  ]);
  return () => {
    for (const off of offs) off();
  };
}
