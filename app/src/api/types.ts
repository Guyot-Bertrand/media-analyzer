// Types de la couche `api` : méthodes, requêtes et réponses tirées du contrat (`@contract`, jamais
// recopié), transport vers le moteur et hôte (fichiers locaux). Trois transports les satisfont :
// pont local, mock d'enregistrements, Tauri (M6b).
import type { Answer, EngineByteMethods, EngineMethods, Event, Reply } from "@contract";

/** Méthode du moteur à réponse JSON. */
export type Method = keyof EngineMethods;
/** Requête d'une méthode. */
export type Req<M extends Method> = EngineMethods[M]["request"];
/** Réponse d'une méthode. */
export type Res<M extends Method> = EngineMethods[M]["response"];
/** Méthode du moteur qui rend des octets hors JSON. */
export type ByteMethod = keyof EngineByteMethods;
/** Requête d'une méthode d'octets. */
export type ByteReq<B extends ByteMethod> = EngineByteMethods[B]["request"];

/** Méthodes dont la réponse est une `Reply` (prête ou différée). */
export type ReplyMethod = { [M in Method]: Res<M> extends Reply<unknown> ? M : never }[Method];
/** Valeur portée par la `Reply` d'une méthode. */
export type ReplyValue<M extends ReplyMethod> = Res<M> extends Reply<infer T> ? T : never;
/** Méthodes dont la réponse est une `Answer` (toujours immédiate, session citée). */
export type AnswerMethod = { [M in Method]: Res<M> extends Answer<unknown> ? M : never }[Method];
/** Valeur portée par l'`Answer` d'une méthode. */
export type AnswerValue<M extends AnswerMethod> = Res<M> extends Answer<infer T> ? T : never;

/**
 * Raison d'une perte de la connexion, quand elle est connue : `taken-over`, un autre onglet a pris
 * la main sur le pont (aucune reconnexion automatique, l'interface propose de la reprendre).
 */
export type DownReason = "taken-over" | "token";

/** Voie vers le moteur : appels, octets, événements et état de la connexion. */
export interface Transport {
  /** Rejette en `EngineFailure` (erreur du moteur) ou `TransportFailure`. */
  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>>;
  /** `null` : le moteur n'a pas (encore) les octets. */
  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null>;
  /** Rend la fonction de désabonnement. */
  onEvent(listener: (e: Event) => void): () => void;
  /**
   * `true` à chaque (re)connexion, `false` à la perte (avec sa raison si elle est connue). Rend la
   * fonction de désabonnement.
   */
  onConnection(listener: (up: boolean, reason?: DownReason) => void): () => void;
  /**
   * Retente la connexion si elle est perdue (une tentative en cours est partagée) ; rend vrai si
   * la connexion est ouverte à la fin, faux sinon. Les changements s'apprennent aussi par
   * `onConnection`.
   */
  reconnect(): Promise<boolean>;
  dispose(): void;
}

/** État d'un chemin local. */
export interface FileStat {
  isFile: boolean;
  size: number;
  modifiedMs: number;
}

/** Entrée d'un dossier, pour la complétion d'un chemin. */
export interface PathEntry {
  name: string;
  isDir: boolean;
}

/** Entrée d'un dossier listé (taille et date `null` si illisibles). */
export interface DirEntry {
  name: string;
  isDir: boolean;
  size: number | null;
  modifiedMs: number | null;
}

/** Contenu d'un dossier ; `truncated` : il manque des entrées (trop nombreuses, ou lecture en erreur en cours de liste). */
export interface DirListing {
  entries: DirEntry[];
  truncated: boolean;
}

export type ListResult =
  | { ok: true; listing: DirListing }
  | { ok: false; reason: "missing" | "denied" };

/**
 * Lancement de l'application (`GET host/info` du pont) : version, mode (`foreground` : binaire
 * installé au premier plan, seul à accepter « Quitter » ; `serve` : service de session ; `dev` :
 * développement, mock ; `window` : application à fenêtre, sans pont ni jeton) et jeton exigé ou non.
 */
export interface HostInfo {
  version: string;
  mode: "foreground" | "serve" | "dev" | "window";
  token: boolean;
}

/** Accès de l'hôte aux fichiers locaux et au lancement (hors contrat du moteur). */
export interface Host {
  readonly kind: "bridge" | "mock" | "tauri";
  /** `null` : chemin absent ou illisible. */
  stat(path: string): Promise<FileStat | null>;
  complete(prefix: string): Promise<PathEntry[]>;
  /** Contenu d'un dossier (chemin absolu). Une panne de transport lève `TransportFailure`. */
  list(dir: string): Promise<ListResult>;
  /** Dossier personnel ; `null` s'il est inconnu. */
  home(): Promise<string | null>;
  /** Version, mode et jeton du lancement. */
  info(): Promise<HostInfo>;
  /**
   * « Quitter l'application » (premier plan seulement) : l'hôte s'arrête après avoir répondu.
   * Rejette `TransportFailure` s'il refuse (hors premier plan) ou ne répond pas.
   */
  quit(): Promise<void>;
  readonly canDropFiles: boolean;
}
