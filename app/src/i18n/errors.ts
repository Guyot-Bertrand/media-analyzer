// Messages des échecs de la couche `api` : chaque `ApiError` du contrat et chaque genre de
// `TransportFailure` a son identifiant `err-*` dans `ui.ftl`. Jamais de texte système : le
// `detail` d'un échec du transport (code HTTP, errno, texte du pont) n'est pas affiché.
import type {
  ApiError,
  IoKind,
  MsgRef,
  NotDecodableReason,
  NetErrorName,
  NotReadyReason,
  UnsupportedReason,
} from "@contract";
import { TransportFailure, type TransportFailureKind } from "../api/errors";

/** Identifiant Fluent et paramètres d'un message d'erreur. */
export interface ErrorText {
  id: string;
  args: Record<string, string | number>;
}

// Tables exhaustives (`satisfies`) : une raison ajoutée au contrat ne compile pas sans son message.
const NOT_READY = {
  opening: "err-not-ready-opening",
  not_published: "err-not-ready-not-published",
  not_committed: "err-not-ready-not-committed",
  index_incomplete: "err-not-ready-index-incomplete",
  job_running: "err-not-ready-job-running",
  au_not_loaded: "err-not-ready-au-not-loaded",
} as const satisfies Record<NotReadyReason, string>;

const IO = {
  truncated: "err-io-truncated",
  modified: "err-io-modified",
  discarded: "err-io-discarded",
  not_found: "err-io-not-found",
  access_denied: "err-io-access-denied",
  other: "err-io-other",
  is_directory: "err-io-is-directory",
  opened_media: "err-io-opened-media",
} as const satisfies Record<IoKind, string>;

const NET = {
  unreachable: "err-net-unreachable",
  timeout: "err-net-timeout",
  status: "err-net-status",
  certificate: "err-net-certificate",
  protocol: "err-net-protocol",
  too_large: "err-net-too-large",
  cancelled: "err-net-cancelled",
  refused: "err-net-refused",
  not_copied: "err-net-not-copied",
  not_copied_pending: "err-net-not-copied-pending",
  not_copied_not_media: "err-net-not-copied-not-media",
  not_copied_unreadable: "err-net-not-copied-unreadable",
  not_copied_place: "err-net-not-copied-place",
  not_copied_uncopiable: "err-net-not-copied-uncopiable",
  copy_altered: "err-net-copy-altered",
} as const satisfies Record<NetErrorName, string>;

const NOT_DECODABLE = {
  before_first_rap: "err-not-decodable-before-first-rap",
  leading_of_first_rap: "err-not-decodable-leading-of-first-rap",
  broken_link: "err-not-decodable-broken-link",
  out_of_range: "err-not-decodable-out-of-range",
  start_lost: "err-not-decodable-start-lost",
  missing_reference: "err-not-decodable-missing-reference",
  absent_segment: "err-not-decodable-absent-segment",
} as const satisfies Record<NotDecodableReason, string>;

const UNSUPPORTED = {
  empty_file: "err-unsupported-empty-file",
  unrecognized: "err-unsupported-unrecognized",
  no_video: "err-unsupported-no-video",
  no_transport: "err-unsupported-no-transport",
  not_reference_video: "err-unsupported-not-reference-video",
  no_reference_frame: "err-unsupported-no-reference-frame",
  codec: "err-unsupported-codec",
  no_syntax: "err-unsupported-no-syntax",
  path_not_utf8: "err-unsupported-path-not-utf8",
  not_ott: "err-unsupported-not-ott",
  encrypted: "err-unsupported-encrypted",
  not_mp4: "err-unsupported-not-mp4",
  not_fragment: "err-unsupported-not-fragment",
  not_copied: "err-unsupported-not-copied",
} as const satisfies Record<UnsupportedReason, string>;

/** Genre d'échec propre au mock d'enregistrements. */
type MockKind = Extract<TransportFailureKind, "mock_miss">;

/**
 * Message du genre d'échec du mock, présent seulement dans les constructions qui embarquent le
 * mock (`VITE_MOCK`) et en test : la construction servie par le pont n'en garde aucune trace
 * (`cargo xtask ui check` y cherche `mock_miss`), la branche morte étant retirée à la construction.
 */
const MOCK_TRANSPORT: Record<MockKind, string> | Record<never, string> =
  import.meta.env.VITE_MOCK === "1" || import.meta.env.MODE === "test"
    ? { mock_miss: "err-transport-mock-miss" }
    : {};

const TRANSPORT = {
  disconnected: "err-transport-disconnected",
  token: "err-transport-token",
  unknown_method: "err-transport-unknown-method",
  bad_request: "err-transport-bad-request",
  bytes_method: "err-transport-bytes-method",
  http: "err-transport-http",
  other: "err-transport-other",
  ...MOCK_TRANSPORT,
} as const satisfies Record<Exclude<TransportFailureKind, MockKind>, string>;

function keys<K extends string>(o: Record<K, string>): K[] {
  return Object.keys(o) as K[];
}

// Types d'`ApiError` du contrat : un type ajouté ne compile pas sans être listé ici.
const TYPES = {
  no_session: true,
  session_closed: true,
  not_ready: true,
  unknown_video: true,
  unknown_frame: true,
  unknown_job: true,
  invalid_request: true,
  cancelled: true,
  io: true,
  not_decodable: true,
  decode: true,
  unsupported: true,
  workspace: true,
  settings_changed: true,
  internal: true,
  init_incompatible: true,
  download: true,
  manifest: true,
} as const satisfies Record<ApiError["type"], true>;

/** Types connus d'`ApiError` (pour les tests d'exhaustivité). */
export const API_ERROR_TYPES: readonly ApiError["type"][] = Object.keys(TYPES) as ApiError["type"][];

/** Raisons connues de chaque `ApiError` qui en porte une (pour les tests d'exhaustivité). */
export const API_ERROR_REASONS = {
  not_ready: keys(NOT_READY),
  io: keys(IO),
  not_decodable: keys(NOT_DECODABLE),
  unsupported: keys(UNSUPPORTED),
};

/** Genres connus de `TransportFailure`. */
export const TRANSPORT_FAILURE_KINDS: readonly TransportFailureKind[] = keys(
  TRANSPORT as Record<TransportFailureKind, string>,
);

/** Entrée d'une table, ou `fallback` pour une valeur hors contrat reçue à l'exécution. */
function lookup<K extends string>(table: Record<K, string>, key: K, fallback: string): string {
  return Object.hasOwn(table, key) ? table[key] : fallback;
}

/** Message (`err-*` de `ui.ftl`) d'une erreur du moteur ou d'un échec du transport. */
export function errorMessage(e: ApiError | TransportFailure): ErrorText {
  if (e instanceof TransportFailure) {
    return {
      id: lookup(TRANSPORT as Record<TransportFailureKind, string>, e.kind, "err-transport-other"),
      args: {},
    };
  }
  const none = (id: string): ErrorText => ({ id, args: {} });
  switch (e.type) {
    case "no_session":
      return none("err-no-session");
    case "session_closed":
      return none("err-session-closed");
    case "not_ready":
      return none(lookup(NOT_READY, e.reason, "err-not-ready-other"));
    case "unknown_video":
      return { id: "err-unknown-video", args: { video: e.video } };
    case "unknown_frame": {
      const [order, index] =
        e.frame.order === "decode"
          ? ["decode", e.frame.decode_idx]
          : ["pres", e.frame.pres_idx];
      return { id: "err-unknown-frame", args: { video: e.video, order, index } };
    }
    case "unknown_job":
      return none("err-unknown-job");
    case "invalid_request":
      if (e.field === "download") return none("err-unknown-download");
      return { id: "err-invalid-request", args: { field: e.field } };
    case "cancelled":
      return none("err-cancelled");
    case "io":
      // Échec réseau : son genre, avec l'URL (entière, identifiants compris, dite par le moteur).
      if (e.net !== undefined) {
        return {
          id: lookup(NET, e.net.kind, "err-io-other"),
          args: { url: e.net.url, status: e.net.status ?? 0 },
        };
      }
      return none(lookup(IO, e.kind, "err-io-other"));
    case "not_decodable":
      return {
        id: lookup(NOT_DECODABLE, e.reason, "err-not-decodable-other"),
        // Image perdue ou abîmée dont celle-ci peut dépendre, en ordre de présentation.
        args: e.reason === "missing_reference" ? { missing: e.missing ?? "unknown" } : {},
      };
    case "decode":
      return none("err-decode");
    case "unsupported":
      return none(lookup(UNSUPPORTED, e.reason, "err-unsupported-other"));
    case "workspace":
      return none("err-workspace");
    case "settings_changed":
      return none("err-settings-changed");
    case "internal":
      return none("err-internal");
    case "init_incompatible":
      return none("err-init-incompatible");
    case "download":
      return none("err-download");
    case "manifest":
      return none("err-manifest");
    default: {
      const unknown: never = e;
      void unknown;
      return none("err-internal");
    }
  }
}

/**
 * Message du moteur qui précise une erreur (`decode`, `workspace`, `internal`,
 * `init_incompatible`, `download`, `manifest`), à rendre par
 * `useMsg` sous le message de `errorMessage` ; `null` pour les autres erreurs.
 */
export function errorDetail(e: ApiError | TransportFailure): MsgRef | null {
  if (e instanceof TransportFailure) return null;
  switch (e.type) {
    case "decode":
    case "workspace":
    case "internal":
    case "init_incompatible":
    case "download":
    case "manifest":
      return e.message;
    default:
      return null;
  }
}
