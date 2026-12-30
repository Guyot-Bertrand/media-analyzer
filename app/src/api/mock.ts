// Mock d'enregistrements : rejoue `contract/recordings/*.json` (scénarios enregistrés sur le vrai
// moteur par `cargo xtask mock record`), pour les tests rapides sans moteur. Une requête absente de
// l'enregistrement rejette `mock_miss` ; le mock n'invente jamais de valeur, ni d'octets.
//
// Ce module n'est jamais importé statiquement par le code de l'application : seulement par un
// import dynamique en mode mock, pour rester hors de la construction servie par le pont.
import type { ApiError, Event, JobId, JobInfo, Reply, SessionId } from "@contract";
import { EngineFailure, TransportFailure } from "./errors";
import type {
  ByteMethod,
  ByteReq,
  DirEntry,
  Host,
  ListResult,
  Method,
  Req,
  Res,
  Transport,
} from "./types";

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
  /**
   * Réponses par requête canonique, dans l'ordre enregistré. Une requête répétée plus souvent
   * qu'enregistrée reçoit à nouveau la dernière réponse enregistrée (la dernière se répète).
   */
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
    let key = keyOf(method, request);
    // Le mock enregistre `open` par nom de fichier : un chemin complet vaut son nom de fichier.
    if (method === "open" && !this.replies.has(key)) {
      const path = (request as { path?: unknown }).path;
      if (typeof path === "string" && path.includes("/")) {
        key = keyOf(method, {
          ...(request as object),
          path: path.slice(path.lastIndexOf("/") + 1),
        });
      }
    }
    const entry = this.replies.get(key);
    const recorded = entry?.calls[Math.min(entry.next, entry.calls.length - 1)];
    // Un appel enregistré sans réponse ni erreur ne rend rien d'inventé (pas de `null`).
    if (
      entry === undefined ||
      recorded === undefined ||
      (recorded.error === undefined && !("response" in recorded))
    ) {
      return Promise.reject(
        new TransportFailure("mock_miss", `${key} not recorded in ${this.rec.file}`),
      );
    }
    entry.next += 1;
    if (recorded.error !== undefined) {
      return Promise.reject(new EngineFailure(structuredClone(recorded.error)));
    }
    const response = structuredClone(recorded.response) as Res<M>;
    if (method === "open") {
      this.emitAfterOpen(response as SessionId);
    }
    const reply = response as Partial<Reply<unknown>> | null;
    if (reply !== null && typeof reply === "object" && reply.type === "deferred") {
      const deferred = reply as Extract<Reply<unknown>, { type: "deferred" }>;
      this.completeDeferred(deferred.session, deferred.job);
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

  /** Toujours connecté : rien à retenter. */
  reconnect(): Promise<boolean> {
    return Promise.resolve(true);
  }

  dispose(): void {
    for (const t of this.timers) clearTimeout(t);
    this.timers.clear();
    this.events.clear();
  }

  /**
   * Une réponse différée rejouée dont le `job_result` est enregistré : le mock émet la fin de sa
   * tâche (les enregistrements ne gardent pas l'événement des tâches de requête), à l'état tiré
   * du résultat : `done`, `cancelled` pour une erreur `cancelled`, `failed` pour une autre erreur.
   */
  private completeDeferred(session: SessionId, job: JobId): void {
    const result = this.replies.get(keyOf("job_result", { session, job }))?.calls[0];
    if (result === undefined) return;
    const error = result.error ?? null;
    const state: JobInfo["state"] =
      error === null ? "done" : error.type === "cancelled" ? "cancelled" : "failed";
    const info: JobInfo = {
      job,
      session,
      kind: "query",
      priority: "interactive",
      state,
      progress: null,
      step: null,
      runs: [],
      error,
    };
    this.emitLater([{ type: "job", job: info }]);
  }

  /** Émet après la livraison de la réponse en cours (tâche suivante de la boucle). */
  private emitLater(events: Event[]): void {
    const timer = setTimeout(() => {
      this.timers.delete(timer);
      for (const e of events) {
        for (const l of [...this.events]) {
          try {
            l(structuredClone(e));
          } catch (err) {
            console.error("mock event listener failed", err);
          }
        }
      }
    }, 0);
    this.timers.add(timer);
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
    this.emitLater(events);
  }
}

const MOCK_HOME = "/home/demo";
const MOCK_MODIFIED_MS = 1_700_000_000_000;

function mockFile(name: string, size: number): DirEntry {
  return { name, isDir: false, size, modifiedMs: MOCK_MODIFIED_MS };
}

/**
 * Arborescence fixe de l'hôte du mock : dossier → entrées. `corpus` porte les fichiers des
 * enregistrements du contrat (`MockTransport` accepte leur chemin complet à l'ouverture).
 */
export const MOCK_TREE: Readonly<Record<string, readonly DirEntry[]>> = {
  [MOCK_HOME]: [
    { name: "corpus", isDir: true, size: null, modifiedMs: MOCK_MODIFIED_MS },
    mockFile("notes.txt", 12),
    { name: ".cache", isDir: true, size: null, modifiedMs: MOCK_MODIFIED_MS },
  ],
  [`${MOCK_HOME}/corpus`]: [
    mockFile("es_h264.h264", 65_536),
    mockFile("fmp4_ref.mp4", 1_332_091),
    mockFile("manifest.mpd", 2_813),
    mockFile("master.m3u8", 128),
    mockFile("mp4_h264_aac.mp4", 1_332_469),
    mockFile("mpts_3prog.ts", 1_128_000),
    mockFile("tr_cc.ts", 376_000),
    mockFile("ts_lost.ts", 2_033_220),
    mockFile("ts_ref.ts", 752_000),
  ],
  [`${MOCK_HOME}/.cache`]: [],
};

/**
 * Hôte du mock : aucun fichier local (spec, `Host` du mock). `stat` rend donc toujours `null`
 * (« introuvable ») : voulu, un fichier récent est alors montré disparu dans le mock, et un fichier
 * ouvert est mémorisé avec la taille rendue par le moteur (date de modification inconnue).
 */
export const mockHost: Host = {
  kind: "mock",
  stat: () => Promise.resolve(null),
  complete: () => Promise.resolve([]),
  list(dir: string): Promise<ListResult> {
    // Propre à l'arbre seulement : « constructor » ou « toString » ne sont pas des dossiers.
    const entries = Object.hasOwn(MOCK_TREE, dir) ? MOCK_TREE[dir] : undefined;
    return Promise.resolve(
      entries === undefined
        ? { ok: false, reason: "missing" }
        : {
            ok: true,
            listing: {
              entries: entries.map((e) => ({ ...e })),
              truncated: false,
            },
          },
    );
  },
  home: () => Promise.resolve(MOCK_HOME),
  // Développement : pas de jeton, et rien à arrêter (« Quitter » n'est pas proposé). Même version
  // que l'interface : aucun bandeau de mise à jour.
  info: () => Promise.resolve({ version: __APP_VERSION__, mode: "dev", token: false }),
  quit: () => Promise.reject(new TransportFailure("http", "403 not_foreground")),
  canDropFiles: false,
};
