// Store de l'application (Zustand) : état de la connexion, session courante et ce que les
// événements du moteur en disent (index, tâches, génération de la structure, modes de décodage,
// compteurs du rapport), sélection dans l'arbre, image courante globale (UI.SYNC.01), réglages du
// moteur et préférences de l'interface. Toutes les vues le lisent (`useApp`) ; les données des vues
// se demandent par `useEngineQuery`.
import type {
  AnalysisKind,
  DecodeModeName,
  Event,
  IndexInfo,
  JobId,
  JobInfo,
  LifecycleMessage,
  MsgRef,
  ReportCounts,
  Session,
  SessionId,
  Settings,
  StructureNode,
  VideoFrames,
} from "@contract";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { EngineClient, Snapshot } from "../api/client";
import { EngineFailure } from "../api/errors";
import { capRecent, type PrefsStorage, type UiPrefs } from "./prefs";

/** Image courante : piste vidéo et rang de présentation. */
export interface Current {
  video: number;
  presIdx: number;
}

/** Repli du décodage d'une piste vers le logiciel, tel que le moteur l'a signalé. */
export interface Fallback {
  video: number;
  presIdx: number | null;
  reason: MsgRef;
}

/** Nombre de replis gardés par session. */
const FALLBACK_CAP = 64;

export interface AppState {
  /** `connecting` jusqu'au premier état appris du transport. */
  connection: "connecting" | "up" | "down";
  session: Session | null;
  sessionId: SessionId | null;
  index: IndexInfo | null;
  published: VideoFrames[];
  /** Génération de la structure ; comparée en égalité seulement (elle boucle modulo 2^32). */
  generation: number | null;
  selection: { video: number | null; pid: number | null };
  /** Image courante globale (présentation), suivie par toutes les vues. */
  current: Current | null;
  jobs: Record<JobId, JobInfo>;
  decodeMode: Record<number, DecodeModeName>;
  /** Replis du décodage matériel vers le logiciel (`decode`, `fell_back_to_software`), par arrivée. */
  fallbacks: Fallback[];
  reportCounts: ReportCounts | null;
  analysisAvailable: AnalysisKind[] | null;
  /** Journal du cycle de vie (toutes sessions), par numéro croissant. */
  lifecycle: LifecycleMessage[];
  settings: Settings | null;
  prefs: UiPrefs;
  /**
   * Recherche plein texte active dans le rapport : l'état agrégé des nœuds de l'arbre ne la suit
   * pas (le moteur compte les messages sans elle), l'arbre le dit.
   */
  reportSearch: boolean;
  /** Image `presIdx` de `video` (par défaut : piste de l'image courante, sinon de la sélection). */
  setCurrent(presIdx: number, video?: number): void;
  /** Sélection d'un flux de l'arbre ; une autre piste vidéo y amène l'image courante (image 0). */
  selectStream(pid: number | null, video: number | null): void;
  applyEvent(e: Event): void;
  applySnapshot(s: Snapshot): void;
  /**
   * Modifie les réglages : `change` s'applique aux réglages relus juste avant l'écriture (le moteur
   * a pu les changer seul, extension mémorisée à l'ouverture), jamais à la copie du store.
   * L'écriture est conditionnelle (`expected` : la relecture) : si le moteur a changé les réglages
   * entre la relecture et l'écriture, il la refuse (`settings_changed`) sans rien effacer, et elle
   * est refaite sur une nouvelle relecture, `SETTINGS_ATTEMPTS` fois au plus. Lectures et écritures
   * des réglages passent une à une, dans l'ordre des appels (`reloadSettings` compris) : aucune
   * relecture partie avant une écriture ne revient après elle. Relecture en échec : rien n'est
   * envoyé. Rejette l'échec du moteur ou du transport : la vue qui a demandé l'écriture l'affiche.
   */
  saveSettings(change: (fresh: Settings) => Settings): Promise<void>;
  /** Relit les réglages du moteur (après une écriture faite par le moteur lui-même), à son tour. */
  reloadSettings(): Promise<void>;
  updatePrefs(p: Partial<UiPrefs>): void;
  /**
   * Retente la connexion (bouton de la barre d'état), y compris le choix du transport s'il a
   * échoué au démarrage : `connection` passe à `connecting` pendant la tentative, puis `up` ou
   * `down`. Rend vrai si la connexion est ouverte.
   */
  reconnect(): Promise<boolean>;
}

/**
 * Essais d'une écriture des réglages refusée parce qu'ils ont changé entre sa relecture et son
 * écriture (`settings_changed`) ; au-delà, l'échec est rendu.
 */
export const SETTINGS_ATTEMPTS = 3;

/** Nombre de messages du journal gardés (`LIFECYCLE_CAP` du moteur). */
const LIFECYCLE_CAP = 256;

/** État propre à une session, remis à zéro par une nouvelle session (objets neufs à chaque fois). */
function sessionReset(): Pick<
  AppState,
  | "index"
  | "published"
  | "generation"
  | "selection"
  | "current"
  | "jobs"
  | "decodeMode"
  | "fallbacks"
  | "reportCounts"
  | "analysisAvailable"
> {
  return {
    index: null,
    published: [],
    generation: null,
    selection: { video: null, pid: null },
    current: null,
    jobs: {},
    decodeMode: {},
    fallbacks: [],
    reportCounts: null,
    analysisAvailable: null,
  };
}

/** Store de l'application ; `dispose` retire ses abonnements au client. */
export type AppStore = StoreApi<AppState> & { dispose(): void };

/** Première piste vidéo analysable de l'arbre (parcours en profondeur, ordre de l'arbre). */
export function firstVideo(node: StructureNode): { pid: number | null; video: number } | null {
  const k = node.kind;
  // Piste que le moteur dit indexée (`analysis`), jamais déduite du codec.
  if (k.type === "stream" && k.analysis === "indexed" && k.video !== null) {
    return { pid: k.pid, video: k.video };
  }
  if (k.type === "raw_es") return { pid: null, video: k.video };
  for (const child of node.children) {
    const found = firstVideo(child);
    if (found !== null) return found;
  }
  return null;
}

/** Index et images publiées tirés du fichier de la session. */
function fileProgress(session: Session): Pick<AppState, "index" | "published"> | null {
  const file = session.file;
  if (file === null) return null;
  return {
    index: file.index,
    published: file.videos.map((v) => ({ video: v.video, published: v.published })),
  };
}

function logFailure(what: string): (e: unknown) => void {
  return (e) => console.error(what, e);
}

export function createAppStore(client: EngineClient, prefsStorage: PrefsStorage): AppStore {
  /** Session dont la première vidéo a été demandée (une fois par session). */
  let firstVideoAsked: SessionId | null = null;
  /** Fin de la dernière lecture ou écriture des réglages demandée (jamais rejetée). */
  let settingsTail: Promise<void> = Promise.resolve();
  /** Exécute `job` après les lectures et écritures des réglages demandées avant lui. */
  function inTurn(job: () => Promise<void>): Promise<void> {
    const run = settingsTail.then(job);
    settingsTail = run.catch(() => undefined);
    return run;
  }

  const store = createStore<AppState>()((set, get) => ({
    connection: "connecting",
    session: null,
    sessionId: null,
    ...sessionReset(),
    lifecycle: [],
    settings: null,
    prefs: prefsStorage.load(),
    reportSearch: false,

    setCurrent(presIdx, video) {
      const s = get();
      const v = video ?? s.current?.video ?? s.selection.video;
      if (v === null) return;
      set({ current: { video: v, presIdx } });
    },

    selectStream(pid, video) {
      const s = get();
      if (video === null || video === s.current?.video) {
        set({ selection: { pid, video } });
        return;
      }
      set({ selection: { pid, video }, current: { video, presIdx: 0 } });
      if (s.sessionId !== null) {
        client
          .answer("select_video", { session: s.sessionId, video })
          .catch(logFailure("select_video failed"));
      }
    },

    applyEvent(e) {
      const s = get();
      switch (e.type) {
        case "session": {
          // Les numéros de session croissent : l'événement tardif d'une session remplacée est ignoré.
          if (e.session === null || (s.sessionId !== null && e.session < s.sessionId)) return;
          const fresh = e.session !== s.sessionId;
          const prev = fresh ? null : s.session;
          set({
            ...(fresh ? sessionReset() : {}),
            sessionId: e.session,
            session: {
              session: e.session,
              state: e.state,
              error: e.error,
              file: prev?.file ?? null,
              suggested: prev?.suggested ?? null,
            },
          });
          refreshSession(e.session);
          return;
        }
        case "lifecycle": {
          const last = s.lifecycle.at(-1);
          if (last !== undefined && e.message.seq <= last.seq) return;
          set({ lifecycle: [...s.lifecycle, e.message].slice(-LIFECYCLE_CAP) });
          return;
        }
        case "resync":
          // Le client relit l'état et le publie (`applySnapshot`).
          return;
        default:
          break;
      }
      const session = e.type === "job" ? e.job.session : e.session;
      if (session !== s.sessionId) return;
      switch (e.type) {
        case "job":
          set({ jobs: { ...s.jobs, [e.job.job]: e.job } });
          return;
        case "index_progress":
          set({ index: e.index, published: e.frames });
          return;
        case "structure_changed":
          if (e.generation !== s.generation) set({ generation: e.generation });
          return;
        case "decode_mode":
          set({ decodeMode: { ...s.decodeMode, [e.video]: e.mode } });
          return;
        case "analysis_available":
          set({ analysisAvailable: e.kinds });
          return;
        case "report_counts":
          set({ reportCounts: e.counts });
          return;
        case "decode":
          if (e.notice.type === "fell_back_to_software") {
            const f: Fallback = { video: e.video, presIdx: e.notice.pres_idx, reason: e.notice.reason };
            set({ fallbacks: [...s.fallbacks, f].slice(-FALLBACK_CAP) });
          }
          // Images corrompues : dites par le rapport (famille Décodage).
          return;
        case "frame":
          // Suivi par la vue de l'image (tickets).
          return;
      }
    },

    applySnapshot(snap) {
      const s = get();
      const id = snap.session.session;
      // Relecture antérieure à une session déjà vue par ses événements : ignorée.
      if (s.sessionId !== null && (id === null || id < s.sessionId)) return;
      const fresh = id !== s.sessionId;
      const jobs: Record<JobId, JobInfo> = {};
      for (const j of snap.jobs?.jobs ?? []) {
        if (j.session === id) jobs[j.job] = j;
      }
      set({
        ...(fresh ? sessionReset() : {}),
        sessionId: id,
        session: snap.session,
        jobs,
        lifecycle: snap.lifecycle.messages.slice(-LIFECYCLE_CAP),
        ...fileProgress(snap.session),
      });
      if (id !== null && snap.session.state === "ready") ensureFirstVideo(id);
    },

    saveSettings(change) {
      return inTurn(async () => {
        for (let attempt = 1; ; attempt += 1) {
          const fresh = await client.call("settings", {});
          try {
            const applied = await client.call("set_settings", { settings: change(fresh), expected: fresh });
            set({ settings: applied });
            return;
          } catch (e) {
            const stale = e instanceof EngineFailure && e.error.type === "settings_changed";
            if (!stale || attempt >= SETTINGS_ATTEMPTS) throw e;
          }
        }
      });
    },

    reloadSettings() {
      return inTurn(async () => {
        const settings = await client.call("settings", {});
        set({ settings });
      });
    },

    updatePrefs(p) {
      const merged = { ...get().prefs, ...p };
      const prefs = { ...merged, recent: capRecent(merged.recent) };
      prefsStorage.save(prefs);
      set({ prefs });
    },

    async reconnect() {
      if (get().connection !== "up") set({ connection: "connecting" });
      const ok = await client.reconnect();
      if (get().connection === "connecting") set({ connection: ok ? "up" : "down" });
      return ok;
    },
  }));

  /** Relit la session (fichier, format suggéré) ; son état reste celui des événements. */
  function refreshSession(id: SessionId): void {
    client.call("session", {}).then((session) => {
      const s = store.getState();
      if (session.session !== id || s.sessionId !== id || s.session === null) return;
      const progress = s.index === null ? fileProgress(session) : null;
      store.setState({
        session: { ...session, state: s.session.state, error: s.session.error },
        ...progress,
      });
      if (s.session.state === "ready") ensureFirstVideo(id);
    }, logFailure("session refresh failed"));
  }

  /**
   * Session prête : première piste vidéo sélectionnée et son image 0 courante (STRUCT.TREE.06),
   * sauf si l'utilisateur a déjà choisi ; génération de la structure connue.
   */
  function ensureFirstVideo(id: SessionId): void {
    if (firstVideoAsked === id) return;
    firstVideoAsked = id;
    client.query("structure", { session: id }).then(
      (structure) => {
        const s = store.getState();
        if (s.sessionId !== id) return;
        const patch: Partial<AppState> = {};
        if (s.generation === null) patch.generation = structure.generation;
        const first = s.selection.pid === null && s.selection.video === null
          ? firstVideo(structure.root)
          : null;
        if (first !== null) {
          patch.selection = first;
          // L'image courante suit la piste choisie (gardée si elle y est déjà).
          if (s.current?.video !== first.video) patch.current = { video: first.video, presIdx: 0 };
          if (first.video !== s.session?.file?.video) {
            client
              .answer("select_video", { session: id, video: first.video })
              .catch(logFailure("select_video failed"));
          }
        }
        store.setState(patch);
      },
      (e: unknown) => {
        if (firstVideoAsked === id) firstVideoAsked = null;
        logFailure("first video selection failed")(e);
      },
    );
  }

  /** Dernière connexion vue montée : la première relit l'état ; le client relit aux suivantes. */
  let everUp = false;
  const offConnection = client.onConnection((up) => {
    store.setState({ connection: up ? "up" : "down" });
    if (!up) return;
    store.getState().reloadSettings().catch(logFailure("settings load failed"));
    if (!everUp) {
      everUp = true;
      client.snapshot().then(
        (snap) => store.getState().applySnapshot(snap),
        logFailure("initial snapshot failed"),
      );
    }
  });
  const offEvent = client.onEvent((e) => store.getState().applyEvent(e));
  const offSnapshot = client.onSnapshot((snap) => store.getState().applySnapshot(snap));
  return {
    ...store,
    dispose() {
      offConnection();
      offEvent();
      offSnapshot();
    },
  };
}
