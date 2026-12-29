// Store de l'application (Zustand) : état de la connexion, session courante et ce que les
// événements du moteur en disent (index, tâches, génération de la structure, modes de décodage,
// compteurs du rapport), sélection dans l'arbre, image courante globale (UI.SYNC.01), réglages du
// moteur et préférences de l'interface. Toutes les vues le lisent (`useApp`) ; les données des vues
// se demandent par `useEngineQuery`.
import type {
  AnalysisKind,
  BoxScopeRef,
  CurveName,
  DecodeModeName,
  DownloadId,
  DownloadInfo,
  Event,
  FactName,
  FieldTarget,
  IndexInfo,
  JobId,
  JobInfo,
  LifecycleMessage,
  ManifestPos,
  ManifestRef,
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
import { EngineFailure, type TransportFailure } from "../api/errors";
import type { HostInfo } from "../api/types";
import { markAutomaticCurrent } from "./goto";
import type { GotoPending } from "./gotoWait";
import { freshHlsView, freshMpdView, type HlsViewState, type MpdViewState } from "./manifestView";
import { capFragmentInits, capRecent, type PrefsStorage, type UiPrefs } from "./prefs";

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

/**
 * Filtre de la vue Transport : par PID ou par programme (l'un ou l'autre), propre à la session.
 * Gardé dans le store pour que « Exporter la vue » exporte ce que la vue montre.
 */
export interface TrFilter {
  by: "pid" | "program" | null;
  value: number;
}

/** Fenêtre des débits par défaut (ms). */
export const DEFAULT_BITRATE_WINDOW_MS = 1000;

/** Nombre de replis gardés par session. */
const FALLBACK_CAP = 64;

/** Variante ou rendu d'un manifeste (cible d'une analyse). */
export interface VariantTarget {
  kind: "variant" | "rendition";
  index: number;
}

/**
 * Analyse d'une variante demandée (UI.OTT.TREE.01) : le moteur rend tout de suite la session de la
 * variante, qui reste `opening` le temps de la reconstitution des segments. Propre à la demande,
 * pas à une session (elle survit au changement de session qui la suit).
 */
export interface VariantRequest {
  /** Session d'où la variante est demandée. */
  from: SessionId;
  /** Première session du manifeste : celle qui l'a ouvert, avant toute demande ([`manifestSession`]). */
  origin: SessionId;
  /** Variante attendue (`null` : retour à un rendu analysé avant la demande). */
  variant: number | null;
  /** Rendu attendu (Representation audio d'un MPD, DASH.VAR.03) ; `variant` est alors `null`. */
  rendition?: number;
  /** Session de la variante, une fois rendue par le moteur. */
  session: SessionId | null;
  /** Ce qui était analysé avant la demande (`null` : le manifeste seul) : l'annulation y revient. */
  previous: VariantTarget | null;
  /** `return` : retour à `previous` après une annulation, ni attente de reconstitution ni annulable. */
  kind: "analysis" | "return";
  /**
   * Méthode demandée : `analyze` (`analyze_variant`, segments reconstitués déjà connus) ou
   * `reconstruct` (« Reconstituer les segments non listés » d'une VOD, `reconstruct`).
   */
  action: "analyze" | "reconstruct";
}

/**
 * Representation d'un MPD : variante ou rendu du manifeste ; `other` : ni l'un ni l'autre (texte,
 * image), le moteur n'en rend pas les segments calculés.
 */
export type ChosenRep = ManifestRef | "other";

/**
 * Playlist montrée par la vue Manifeste (UI.MANIFEST.01) et ligne à y montrer : choisie dans l'arbre,
 * dans la vue, ou par un message du rapport qui porte une ligne (RPT.POS.01). `nonce` change à chaque
 * demande (deux clics sur le même message ramènent deux fois la ligne en vue).
 */
export interface ManifestTarget {
  playlist: ManifestRef;
  line: number | null;
  /** Élément d'un MPD sur cette ligne (`ManifestPos.path`). */
  path: string | null;
  /**
   * Representation d'un MPD choisie dans l'arbre (ses segments calculés sont montrés) ; gardée quand
   * un message mène à une ligne. `null` : aucune, ou playlist HLS.
   */
  chosen: ChosenRep | null;
  nonce: number;
}

/**
 * Filtre du rapport par ligne de manifeste (`ReportFilter.manifest`), posé par un compteur de la
 * marge de la vue Manifeste ; `nonce` : chaque pose est une nouvelle demande (les autres filtres de
 * l'écran sont alors levés).
 */
export interface ReportLine {
  pos: ManifestPos;
  nonce: number;
}

/**
 * Ligne à montrer dans l'onglet Segments (UI.SEG.MARKS.01, DATA.SEG.01) : un segment de la table
 * (`index`, rang à partir de 0) ou un événement de la liste (`seq`, rang à partir de 1), demandé par
 * un losange de la barre de position ou un lien du panneau Données. `nonce` change à chaque demande.
 */
export interface SegmentsTarget {
  sub: "segments" | "events";
  /** Rang de la ligne dans sa liste (à partir de 0). */
  row: number;
  nonce: number;
}

/**
 * Boîte à montrer (Rapport, position d'un message MP4, MP4.CHECK.01) : offset dans la portée
 * `scope` (le fichier, ou le segment de `ReportRow.segment`), cherché par `box_goto` dans l'arbre
 * de la portée. `nonce` change à chaque demande.
 */
export interface BoxTarget {
  scope: BoxScopeRef;
  offset: number;
  nonce: number;
}

/**
 * Champ à montrer dans la vue brute de l'onglet Syntaxe (« Champ » de la fiche, UI.SHEET.02) : `field`
 * de l'unité `kind` `id`, lu par le moteur à l'image `decodeIdx` de `video`. `nonce` change à chaque
 * demande.
 */
export interface SyntaxTarget {
  video: number;
  decodeIdx: number;
  kind: FieldTarget["kind"];
  id: number;
  field: string;
  nonce: number;
}

/** Fiche demandée par une autre vue, à la ligne `fact` (`null` : la première). */
export interface SheetTarget {
  fact: FactName | null;
  nonce: number;
}

/** Panneaux de l'onglet Timing. */
export type TimingPanel = "drift" | "buffer" | "defects";

/** Défaut de l'onglet Timing : sa règle et sa première image (son message change de numéro à chaque analyse). */
export interface EpisodeRef {
  id: string;
  first_idx: number;
  /** Rang parmi les défauts qui ont ces deux-là en commun (un par CPB) ; absent : le premier. */
  nth?: number;
}

/** Ce que l'onglet Timing montre d'une vidéo. */
export interface TimingPlace {
  /** Fenêtre de temps des graphes (ticks de 27 MHz, fin exclue) ; `null` : tout le fichier. */
  window: readonly [number, number] | null;
  /** Défaut choisi. */
  episode: EpisodeRef | null;
  /** Le défaut choisi par une autre vue reste à centrer, dès que ses instants sont lus. */
  reveal: boolean;
  /** Dernière image (rang de présentation) que la fenêtre a suivie : elle ne la ramène qu'une fois. */
  followed: number | null;
  /** Piste audio demandée ; `null` : celle du moteur. */
  audio: number | null;
  /** Modèle de buffer choisi (`BufferModel.key`) ; `null` : aucun, la vue prend le plus utile. */
  model: string | null;
}

/** État de l'onglet Timing. */
export interface TimingState extends TimingPlace {
  /** Session et vidéo de la place : pour une autre, elle ne vaut plus (`timingOf`). */
  session: SessionId | null;
  video: number | null;
  /** Panneaux que l'utilisateur a ouverts ou repliés ; `null` : jamais choisi, d'après la fenêtre. */
  open: Record<TimingPanel, boolean | null>;
  /** Panneau que l'utilisateur a agrandi. */
  maximized: TimingPanel | null;
  /** Courbes qu'il a retirées. */
  hidden: readonly CurveName[];
  /** Échelle des buffers : bits, ou pour cent de leur taille. */
  unit: "bits" | "pct";
}

const NO_PLACE: TimingPlace = { window: null, episode: null, reveal: false, followed: null, audio: null, model: null };

const timingPlace = ({ window, episode, reveal, followed, audio, model }: TimingPlace): TimingPlace => ({ window, episode, reveal, followed, audio, model });

/** Place de l'onglet Timing dans `video` ; celle d'une autre vidéo ou d'une autre session n'y vaut pas. */
export function timingOf(s: Pick<AppState, "timing">, session: SessionId | null, video: number | null): TimingPlace {
  return s.timing.session === session && s.timing.video === video ? s.timing : NO_PLACE;
}

/** Onglet de la vue centrale demandé par une autre vue (`nonce` : chaque demande compte). */
export interface ViewRequest {
  tab: string;
  nonce: number;
}

function sameRep(a: ChosenRep | null, b: ManifestRef): boolean {
  if (a === null || a === "other") return false;
  if (a.type === "variant") return b.type === "variant" && a.variant === b.variant;
  return a.type === "rendition" && b.type === "rendition" && a.rendition === b.rendition;
}

/** Demande dont la session de la variante attend encore sa reconstitution, ou `null`. */
export function waitingRequest(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): VariantRequest | null {
  const r = s.variantRequest;
  if (r === null || s.sessionId === null) return null;
  // Demande envoyée, réponse pas encore vue : la session d'origine est encore là.
  if (s.sessionId === r.from) return r;
  const derived = r.session === null ? s.sessionId > r.from : s.sessionId === r.session;
  return derived && s.session?.state === "opening" ? r : null;
}

/**
 * Session qui a ouvert le manifeste de la session courante : celle-ci, ou celle d'où sont parties, de
 * proche en proche, les demandes (analyse, retour) qui ont mené à elle. Une session ouverte sans
 * demande est la sienne : un autre manifeste.
 */
export function manifestSession(s: Pick<AppState, "variantRequest" | "sessionId">): number | null {
  const r = s.variantRequest;
  if (r === null || s.sessionId === null) return s.sessionId;
  const derived = r.session === null ? s.sessionId > r.from : s.sessionId === r.session;
  return derived || s.sessionId === r.from ? r.origin : s.sessionId;
}

/** Rien de gardé de la vue Manifeste d'un MPD. */
const NO_MPD = { manifestTarget: null, mpdView: null } as const;

/**
 * Vue Manifeste d'un MPD (demande et état) gardée quand la session `next` remplace la courante, tant
 * que les sessions viennent du même (analyse, annulation, retour, échec) ; sinon oubliée. HLS : rien,
 * la vue suit la variante analysée.
 */
function keptMpd(s: Pick<AppState, "manifestTarget" | "mpdView" | "variantRequest" | "sessionId">, next: SessionId | null): Pick<AppState, "manifestTarget" | "mpdView"> {
  if (next === null || manifestSession({ variantRequest: s.variantRequest, sessionId: next }) !== manifestSession(s)) return NO_MPD;
  const last = s.manifestTarget;
  // `chosen` et `path` ne viennent que d'un MPD.
  return { manifestTarget: last !== null && (last.chosen !== null || last.path !== null) ? last : null, mpdView: s.mpdView };
}

/**
 * Demande d'analyse réglée (`request`). La session courante peut n'en être pas issue (fichier ouvert
 * avant la réponse) : ce qui était gardé pour elle dans la vue Manifeste est alors oublié.
 */
function settledRequest(s: AppState, request: VariantRequest | null): Partial<AppState> {
  const same = manifestSession({ variantRequest: request, sessionId: s.sessionId }) === manifestSession(s);
  return same ? { variantRequest: request } : { variantRequest: request, ...NO_MPD };
}

/** Session fermée sans qu'une analyse la remplace : plus rien à garder de ses vues. */
function closedForGood(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): boolean {
  return s.session?.state === "closed" && waitingRequest(s) === null;
}

/**
 * Variante dont l'analyse attend sa reconstitution, ou `null`. Jamais « analysée » avant que la
 * session soit prête.
 */
export function pendingVariant(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): number | null {
  const r = waitingRequest(s);
  return r !== null && r.kind === "analysis" ? r.variant : null;
}

/** Rendu dont l'analyse attend (DASH.VAR.03), ou `null`. */
export function pendingRendition(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): number | null {
  const r = waitingRequest(s);
  return r !== null && r.kind === "analysis" ? (r.rendition ?? null) : null;
}

/** Méthode de la demande en attente (`analyze`, `reconstruct`), ou `null` sans attente d'une variante. */
export function pendingAction(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): VariantRequest["action"] | null {
  const r = waitingRequest(s);
  return r !== null && r.kind === "analysis" ? r.action : null;
}

/** Une analyse attend sa reconstitution (l'écran principal est gardé). */
export function analysisPending(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): boolean {
  return waitingRequest(s) !== null;
}

/** L'attente peut être annulée : le moteur a rendu la session de la variante, et c'est la courante. */
export function cancellable(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): boolean {
  const r = waitingRequest(s);
  return r !== null && r.kind === "analysis" && r.session !== null && s.sessionId === r.session;
}

/** Demande dont la session de la variante a échoué (sa reconstitution ou son ouverture), ou `null`. */
export function failedVariant(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): VariantRequest | null {
  const r = s.variantRequest;
  if (r === null || s.sessionId === null || s.session?.state !== "failed" || s.session.error === null) return null;
  const mine = r.session === null ? s.sessionId > r.from : s.sessionId === r.session;
  return mine ? r : null;
}

/**
 * L'écran du manifeste est gardé sans session prête : analyse en attente, ou en échec (dit dans un
 * dialogue) tant que l'utilisateur n'en est pas revenu.
 */
export function manifestKept(s: Pick<AppState, "variantRequest" | "sessionId" | "session">): boolean {
  return analysisPending(s) || failedVariant(s) !== null;
}

export interface AppState {
  /**
   * `connecting` jusqu'au premier état appris du transport ; `taken-over` : un autre onglet a pris
   * la main sur le pont (pas de reconnexion automatique, `reconnect` la reprend) ; `token` : le
   * pont exige un jeton que l'onglet n'a pas, ou refuse le sien.
   */
  connection: "connecting" | "up" | "down" | "taken-over" | "token";
  /** Lancement (version, mode, jeton), lu auprès de l'hôte ; `null` tant qu'il n'est pas connu. */
  hostInfo: HostInfo | null;
  /** « Quitter l'application » a abouti : l'hôte est arrêté, plus rien n'est demandé au moteur. */
  stopped: boolean;
  /** « Quitter l'application » a échoué : montré à l'utilisateur jusqu'à ce qu'il le ferme. */
  quitError: EngineFailure | TransportFailure | null;
  session: Session | null;
  sessionId: SessionId | null;
  /** Analyse de variante demandée et pas encore ouverte ; `null` sinon. */
  variantRequest: VariantRequest | null;
  index: IndexInfo | null;
  published: VideoFrames[];
  /** Génération de la structure ; comparée en égalité seulement (elle boucle modulo 2^32). */
  generation: number | null;
  selection: { video: number | null; pid: number | null };
  /** Image courante globale (présentation), suivie par toutes les vues. */
  current: Current | null;
  /** Filtre de la vue Transport (session courante). */
  trFilter: TrFilter;
  /** Fenêtre des statistiques de la vue Débits (ms). */
  bitrateWindowMs: number;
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
  /**
   * Message à sélectionner dans le rapport (« Voir dans le rapport » d'une image non décodable),
   * jusqu'à ce que le rapport l'ait sélectionné ou abandonné ; propre à la session.
   */
  reportReveal: ReportReveal | null;
  /**
   * « Aller à » une image pas encore indexée, en attente de l'indexation puis de l'image peinte
   * (`gotoWait.ts`) ; propre à la session.
   */
  gotoPending: GotoPending | null;
  /**
   * Playlist et ligne de la vue Manifeste ; `null` : celle par défaut (variante analysée, sinon maître).
   * MPD : gardée par les sessions qui viennent du même (`keptMpd`).
   */
  manifestTarget: ManifestTarget | null;
  /** État de la vue Manifeste d'un MPD, gardé comme `manifestTarget` ; `null` : jamais montrée. */
  mpdView: MpdViewState | null;
  /** État de la vue Manifeste d'une playlist HLS, propre à la session. */
  hlsView: HlsViewState | null;
  /** Filtre du rapport par ligne de manifeste, ou `null` ; propre à la session (`ReportTable/reveal.ts`). */
  reportLine: ReportLine | null;
  /**
   * Hôtes ouverts malgré une erreur de certificat (`Event::TlsInsecure`, NET.TLS.02), sans
   * doublon, dans l'ordre d'arrivée ; propres à la session (le moteur les redit à chaque session).
   */
  insecureHosts: string[];
  /** Ligne à montrer dans l'onglet Segments, ou `null` ; propre à la session. */
  segmentsTarget: SegmentsTarget | null;
  /**
   * Téléchargements (`Event::Download`, NET.DL.01, NET.DL.02), par identifiant, chacun à son état
   * le plus avancé ; hors session (gardés quand la session change).
   */
  downloads: Record<DownloadId, DownloadInfo>;
  /** Onglet demandé à la vue centrale (losange de la barre, liens du panneau Données). */
  viewRequest: ViewRequest | null;
  /** Onglet montré par l'écran principal (écrit par lui), `null` sans onglet. */
  activeTab: string | null;
  /** Boîte à montrer dans l'onglet Boîtes ou dans le détail d'un segment, ou `null` ; propre à la session. */
  boxTarget: BoxTarget | null;
  /** Champ à montrer dans la vue brute, jusqu'à ce qu'elle l'ait montré ou abandonné ; propre à la session. */
  syntaxTarget: SyntaxTarget | null;
  /** Ligne de la fiche à montrer, jusqu'à ce qu'elle le soit ; propre à la session. */
  sheetTarget: SheetTarget | null;
  /**
   * Fois où le moteur a pris une autre vidéo (`select_video` réglé). Il situe sur elle les messages et les
   * occurrences qui ne sont à aucune vidéo (RPT.VIDEO.01) : ce compte entre dans la clé de leurs lectures.
   */
  videoTaken: number;
  /** Onglet Timing : place dans la vidéo, et choix de l'utilisateur, gardés d'une vidéo et d'une session à l'autre. */
  timing: TimingState;
  /** Change la place de l'onglet Timing dans `video`. */
  keepTiming(session: SessionId, video: number, change: Partial<TimingPlace>): void;
  /** Choix de l'utilisateur dans l'onglet Timing : jamais un défaut dû à la fenêtre. */
  chooseTiming(change: Partial<Pick<TimingState, "open" | "maximized" | "hidden" | "unit">>): void;
  /** Montre l'onglet Timing sur `video`, son défaut `episode` choisi et centré. */
  openTiming(target: { video: number; episode: EpisodeRef | null }): void;
  /** Montre un champ dans la vue brute de l'onglet Syntaxe, ouverte si elle ne l'est pas. */
  openSyntaxField(target: Omit<SyntaxTarget, "nonce">): void;
  /** Montre la fiche de la vidéo (onglet Syntaxe), à la ligne `fact` s'il y en a une. */
  openSheet(fact: FactName | null): void;
  /** Montre la ligne `row` de la liste `sub` de l'onglet Segments, et l'onglet. */
  showSegments(sub: SegmentsTarget["sub"], row: number): void;
  /**
   * Montre la boîte à `offset` de la portée `scope` : dans le détail de son segment (onglet
   * Segments) pour une portée `segment`, sinon dans l'onglet Boîtes.
   */
  showBox(scope: BoxScopeRef, offset: number): void;
  /** Demande l'onglet `tab` de la vue centrale. */
  showView(tab: string): void;
  /**
   * Montre la playlist `playlist` dans la vue Manifeste, à la ligne `line` (`null` : sans ligne) ; MPD :
   * sur l'élément `path` de cette ligne ; sans ligne, `chosen` devient la Representation choisie.
   */
  showManifest(playlist: ManifestRef, line: number | null, path?: string | null, chosen?: ChosenRep | null): void;
  /**
   * L'analyse de la Representation `rep` d'un MPD est lancée : elle est choisie dans la vue Manifeste.
   * Sans effet si la vue, à l'écran, la montre déjà.
   */
  chooseAnalyzed(rep: ManifestRef): void;
  /** Modifie l'état de la vue Manifeste du MPD `owner` ; sans effet si ce n'est plus le courant. */
  keepMpdView(owner: SessionId, change: (v: MpdViewState) => Partial<MpdViewState>): void;
  /** De même pour la vue d'une playlist HLS de la session `owner`. */
  keepHlsView(owner: SessionId, change: (v: HlsViewState) => Partial<HlsViewState>): void;
  /** Image `presIdx` de `video` (par défaut : piste de l'image courante, sinon de la sélection). */
  setCurrent(presIdx: number, video?: number): void;
  /** Sélection d'un flux de l'arbre ; une autre piste vidéo y amène l'image courante (image 0). */
  selectStream(pid: number | null, video: number | null): void;
  setTrFilter(f: TrFilter): void;
  /**
   * Demande l'analyse de la variante `variant` du manifeste ouvert : se règle quand le moteur a
   * rendu la session de la variante (qui attend alors sa reconstitution) ; rejette son refus.
   */
  analyzeVariant(variant: number, previous: VariantTarget | null): Promise<void>;
  /** Analyse d'un rendu (Representation audio d'un MPD) : même attente que `analyzeVariant`. */
  analyzeRendition(rendition: number, previous: VariantTarget | null): Promise<void>;
  /**
   * « Reconstituer les segments non listés » d'une variante de VOD (`reconstruct`, HLS.RECON.04) :
   * même attente que `analyzeVariant` (session de la variante en ouverture le temps de la
   * reconstitution, annulable par `cancelVariant`), la variante rouverte avec ses segments.
   */
  reconstructVariant(variant: number, previous: VariantTarget | null): Promise<void>;
  /**
   * Abandonne l'attente : `analyze_variant` (variante d'avant, ou `null` : manifeste seul) ou
   * `analyze_rendition` à la session en attente y revient, le moteur gardant manifeste, contrôle,
   * reconstitutions et identifiants. Le retour n'est pas une attente annulable. Sans effet sans
   * attente, avant la réponse du moteur à la demande, ou pendant un retour. Rejette le refus du
   * moteur (l'attente reste alors annulable).
   */
  cancelVariant(): Promise<void>;
  /**
   * Revient à ce qui était analysé avant une demande dont la session a échoué (session `failed`, non
   * fermée, acceptée par le moteur) ; rejette le refus du moteur.
   */
  leaveFailedVariant(): Promise<void>;
  setBitrateWindow(ms: number): void;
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

/** Message du rapport à sélectionner (voir `ReportTable/reveal.ts`). */
export interface ReportReveal {
  session: SessionId;
  seq: number;
  /** Clé de son groupe : identifiant Fluent et PID. */
  id: string;
  pid: number | null;
  /** Navigation encore valable (`beginNavigation` : la dernière gagne, image courante inchangée). */
  holds: () => boolean;
}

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
  | "trFilter"
  | "jobs"
  | "decodeMode"
  | "fallbacks"
  | "reportCounts"
  | "analysisAvailable"
  | "reportReveal"
  | "gotoPending"
  | "manifestTarget"
  | "mpdView"
  | "hlsView"
  | "reportLine"
  | "insecureHosts"
  | "segmentsTarget"
  | "boxTarget"
  | "syntaxTarget"
  | "sheetTarget"
  | "videoTaken"
> {
  return {
    index: null,
    published: [],
    generation: null,
    selection: { video: null, pid: null },
    current: null,
    trFilter: { by: null, value: 0 },
    jobs: {},
    decodeMode: {},
    fallbacks: [],
    reportCounts: null,
    analysisAvailable: null,
    reportReveal: null,
    gotoPending: null,
    ...NO_MPD,
    hlsView: null,
    reportLine: null,
    insecureHosts: [],
    segmentsTarget: null,
    boxTarget: null,
    syntaxTarget: null,
    sheetTarget: null,
    videoTaken: 0,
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
  // Piste MP4 (M8b) : `video` présent seulement pour une piste vidéo indexée ; track_ID en `pid`.
  if (k.type === "track" && k.video !== null) return { pid: k.track_id, video: k.video };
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

// Fusion monotone (revue finale C-I1) : les réponses du pont et ses événements n'ont pas d'ordre
// garanti entre eux ; une relecture (`applySnapshot`) ou un événement rejoué ne fait jamais reculer
// ce que le store sait déjà d'une même session.

/** Rang d'un état de session : une relecture de rang inférieur ne remplace pas l'état connu. */
const SESSION_RANK: Record<Session["state"], number> = {
  idle: 0,
  opening: 1,
  needs_format: 2,
  ready: 3,
  failed: 4,
  closed: 4,
};

const JOB_RANK: Record<JobInfo["state"], number> = {
  pending: 0,
  running: 1,
  done: 2,
  failed: 2,
  cancelled: 2,
};

/**
 * Images publiées de la piste `video` (0 si inconnue). Les vues sélectionnent la liste entière
 * (`useApp((s) => s.published)`) et en tirent la piste au rendu : un sélecteur ne lit jamais d'état
 * local ni de propriété (revue finale V-I1), sinon un changement du store arrivé entre le rendu et
 * l'abonnement peut être manqué.
 */
export function publishedOf(published: readonly VideoFrames[], video: number | null): number | null {
  if (video === null) return null;
  return published.find((p) => p.video === video)?.published ?? null;
}

/** Index le plus avancé : fini (complet ou annulé) d'abord, puis le plus d'octets lus. */
export function laterIndex(a: IndexInfo | null, b: IndexInfo | null): IndexInfo | null {
  if (a === null) return b;
  if (b === null) return a;
  const endA = a.complete || a.cancelled;
  const endB = b.complete || b.cancelled;
  if (endA !== endB) return endA ? a : b;
  return b.bytes_done >= a.bytes_done ? b : a;
}

/** Images publiées : le plus grand nombre de chaque piste. */
export function laterPublished(a: VideoFrames[], b: VideoFrames[]): VideoFrames[] {
  const out = new Map<number, number>();
  for (const v of [...a, ...b]) out.set(v.video, Math.max(out.get(v.video) ?? 0, v.published));
  return [...out].map(([video, published]) => ({ video, published }));
}

/** État le plus avancé d'une tâche ; à rang égal, `b` (le plus récent dans l'ordre d'arrivée). */
export function laterJob(a: JobInfo | undefined, b: JobInfo): JobInfo {
  if (a === undefined) return b;
  return JOB_RANK[a.state] > JOB_RANK[b.state] ? a : b;
}

const DOWNLOAD_RANK: Record<DownloadInfo["state"], number> = { running: 0, done: 1, cancelled: 1, failed: 1 };

/**
 * État le plus avancé d'un téléchargement : un état final n'est jamais remplacé par `running` ;
 * deux états `running` gardent le plus récent dans l'ordre d'arrivée (`b`).
 */
export function laterDownload(a: DownloadInfo | undefined, b: DownloadInfo): DownloadInfo {
  if (a === undefined) return b;
  return DOWNLOAD_RANK[a.state] > DOWNLOAD_RANK[b.state] ? a : b;
}

/** Téléchargements gardés par le store (les plus récents) : la carte ne grandit pas sans fin. */
export const DOWNLOADS_CAP = 32;

/** Les `DOWNLOADS_CAP` téléchargements aux identifiants les plus grands (revue M11). */
export function keepDownloads(all: Record<DownloadId, DownloadInfo>): Record<DownloadId, DownloadInfo> {
  const ids = Object.keys(all).map(Number);
  if (ids.length <= DOWNLOADS_CAP) return all;
  const kept = ids.sort((a, b) => b - a).slice(0, DOWNLOADS_CAP);
  return Object.fromEntries(kept.map((id) => [id, all[id]])) as Record<DownloadId, DownloadInfo>;
}

/** Journal fusionné par numéro (union, ordre croissant, plafonné). */
export function mergeLifecycle(a: LifecycleMessage[], b: LifecycleMessage[]): LifecycleMessage[] {
  const bySeq = new Map<number, LifecycleMessage>();
  for (const m of [...a, ...b]) bySeq.set(m.seq, m);
  return [...bySeq.values()].sort((x, y) => x.seq - y.seq).slice(-LIFECYCLE_CAP);
}

function logFailure(what: string): (e: unknown) => void {
  return (e) => console.error(what, e);
}

export function createAppStore(client: EngineClient, prefsStorage: PrefsStorage): AppStore {
  /** Session dont la première vidéo a été demandée (une fois par session). */
  let firstVideoAsked: SessionId | null = null;
  /**
   * Événements d'une session pas encore connue reçus pendant la relecture initiale (session
   * ouverte avant le chargement de la page) : rejoués après elle. `null` hors de cette relecture.
   */
  let early: Event[] | null = null;
  /** Fin de la dernière lecture ou écriture des réglages demandée (jamais rejetée). */
  let settingsTail: Promise<void> = Promise.resolve();

  /** Exécute `job` après les lectures et écritures des réglages demandées avant lui. */
  function inTurn(job: () => Promise<void>): Promise<void> {
    const run = settingsTail.then(job);
    settingsTail = run.catch(() => undefined);
    return run;
  }

  const store = createStore<AppState>()((set, get) => {
  /**
   * Numéro des demandes de ligne de l'onglet Segments : propre au store, il ne repart jamais de
   * zéro (la demande servie est remise à `null`, la suivante doit rester nouvelle).
   */
  let segmentsNonce = 0;
  /** Numéro des demandes de la vue Manifeste : de même, la vue reste montée d'une session à l'autre. */
  let manifestNonce = 0;
  /** Numéro des demandes de l'onglet Syntaxe (champ, ligne de la fiche). */
  let syntaxNonce = 0;
  /**
   * Demande d'analyse (`analyze_variant`, `analyze_rendition`) ou de reconstitution (`reconstruct`)
   * d'une variante ou d'un rendu.
   */
  const requestVariant = (target: VariantTarget, previous: VariantTarget | null, action: VariantRequest["action"]): Promise<void> => {
    const s = get();
    const from = s.sessionId;
    if (from === null || waitingRequest(s) !== null) return Promise.resolve();
    const { index } = target;
    const wanted = target.kind === "variant" ? { variant: index } : { variant: null, rendition: index };
    const before = s.variantRequest;
    set({ variantRequest: { from, origin: manifestSession(s) ?? from, ...wanted, session: null, previous, kind: "analysis", action } });
    const sent =
      target.kind === "rendition"
        ? client.call("analyze_rendition", { session: from, rendition: index })
        : action === "reconstruct"
          ? client.call("reconstruct", { session: from, variant: index })
          : client.call("analyze_variant", { session: from, variant: index });
    return sent.then(
      (id) => {
        set((cur) =>
          cur.variantRequest?.from === from ? settledRequest(cur, { ...cur.variantRequest, session: id }) : {},
        );
      },
      (e: unknown) => {
        // Refus : la demande d'avant, qui a mené à la session courante, reprend sa place.
        set((cur) => (cur.variantRequest?.from === from ? settledRequest(cur, before) : {}));
        throw e;
      },
    );
  };
  return {
    connection: "connecting",
    hostInfo: null,
    stopped: false,
    quitError: null,
    downloads: {},
    session: null,
    sessionId: null,
    variantRequest: null,
    ...sessionReset(),
    lifecycle: [],
    settings: null,
    prefs: prefsStorage.load(),
    reportSearch: false,
    bitrateWindowMs: DEFAULT_BITRATE_WINDOW_MS,
    viewRequest: null,
    activeTab: null,
    timing: { session: null, video: null, ...NO_PLACE, open: { drift: null, buffer: null, defects: null }, maximized: null, hidden: [], unit: "bits" },

    keepTiming(session, video, change) {
      set((cur) => ({ timing: { ...cur.timing, session, video, ...timingPlace(timingOf(cur, session, video)), ...change } }));
    },

    chooseTiming(change) {
      set((cur) => ({ timing: { ...cur.timing, ...change } }));
    },

    openTiming({ video, episode }) {
      const s = get();
      if (s.sessionId === null) return;
      // La sélection peut être ailleurs (audio, structure) sans que l'image courante ait changé de vidéo.
      if (video !== s.selection.video || video !== s.current?.video) s.selectStream(s.session?.file?.root.type === "transport_stream" ? video : null, video);
      if (episode !== null) s.keepTiming(s.sessionId, video, { episode, reveal: true });
      s.showView("timing");
    },

    showSegments(sub, row) {
      set((cur) => ({
        segmentsTarget: { sub, row, nonce: ++segmentsNonce },
        viewRequest: { tab: "segments", nonce: (cur.viewRequest?.nonce ?? 0) + 1 },
      }));
    },

    showBox(scope, offset) {
      set((cur) => {
        const viewRequest = { tab: scope.type === "segment" ? "segments" : "boxes", nonce: (cur.viewRequest?.nonce ?? 0) + 1 };
        const boxTarget = { scope, offset, nonce: (cur.boxTarget?.nonce ?? 0) + 1 };
        return scope.type === "segment"
          ? { boxTarget, viewRequest, segmentsTarget: { sub: "segments", row: scope.index, nonce: ++segmentsNonce } }
          : { boxTarget, viewRequest };
      });
    },

    showView(tab) {
      set((cur) => ({ viewRequest: { tab, nonce: (cur.viewRequest?.nonce ?? 0) + 1 } }));
    },

    openSyntaxField(target) {
      set({ syntaxTarget: { ...target, nonce: ++syntaxNonce } });
      if (!get().prefs.syntaxRaw) get().updatePrefs({ syntaxRaw: true });
      get().showView("syntax");
    },

    openSheet(fact) {
      set({ sheetTarget: { fact, nonce: ++syntaxNonce } });
      get().showView("syntax");
    },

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
          .then(() => set((x) => (x.sessionId === s.sessionId ? { videoTaken: x.videoTaken + 1 } : x)))
          .catch(logFailure("select_video failed"));
      }
    },

    setTrFilter(f) {
      set({ trFilter: f });
    },

    analyzeVariant(variant, previous) {
      return requestVariant({ kind: "variant", index: variant }, previous, "analyze");
    },

    analyzeRendition(rendition, previous) {
      return requestVariant({ kind: "rendition", index: rendition }, previous, "analyze");
    },

    reconstructVariant(variant, previous) {
      return requestVariant({ kind: "variant", index: variant }, previous, "reconstruct");
    },

    showManifest(playlist, line, path = null, chosen = null) {
      set((cur) => {
        const last = cur.manifestTarget;
        const kept = line === null ? chosen : (last?.chosen ?? null);
        return { manifestTarget: { playlist, line, path, chosen: kept, nonce: ++manifestNonce } };
      });
    },

    chooseAnalyzed(rep) {
      const s = get();
      if (s.mpdView?.shown === true && sameRep(s.manifestTarget?.chosen ?? null, rep)) return;
      s.showManifest({ type: "master" }, null, null, rep);
    },

    keepMpdView(owner, change) {
      set((cur) => {
        if (manifestSession(cur) !== owner || closedForGood(cur)) return {};
        const v = cur.mpdView?.owner === owner ? cur.mpdView : freshMpdView(owner);
        return { mpdView: { ...v, ...change(v) } };
      });
    },

    keepHlsView(owner, change) {
      set((cur) => {
        if (cur.sessionId !== owner || closedForGood(cur)) return {};
        const v = cur.hlsView?.owner === owner ? cur.hlsView : freshHlsView(owner);
        return { hlsView: { ...v, ...change(v) } };
      });
    },

    async cancelVariant() {
      const s = get();
      const r = waitingRequest(s);
      if (r === null || r.session === null || s.sessionId !== r.session || r.kind !== "analysis") return;
      // Retour déclaré avant l'envoi : le moteur émet `opening` de la session de retour avant de
      // répondre, et un second clic ou Échap n'a plus rien à annuler.
      const back: VariantRequest = {
        from: r.session,
        origin: r.origin,
        variant: r.previous?.kind === "variant" ? r.previous.index : null,
        session: null,
        previous: null,
        kind: "return",
        action: "analyze",
      };
      set({ variantRequest: back });
      try {
        const id =
          r.previous?.kind === "rendition"
            ? await client.call("analyze_rendition", { session: r.session, rendition: r.previous.index })
            : await client.call("analyze_variant", {
                session: r.session,
                variant: r.previous?.kind === "variant" ? r.previous.index : null,
              });
        set((cur) => (cur.variantRequest === back ? settledRequest(cur, { ...back, session: id }) : {}));
      } catch (e) {
        set((cur) => (cur.variantRequest === back ? settledRequest(cur, r) : {}));
        throw e;
      }
    },

    async leaveFailedVariant() {
      const s = get();
      const r = failedVariant(s);
      if (r === null || s.sessionId === null) return;
      const session = s.sessionId;
      const back: VariantRequest = {
        from: session,
        origin: r.origin,
        variant: r.previous?.kind === "variant" ? r.previous.index : null,
        session: null,
        previous: null,
        kind: "return",
        action: "analyze",
      };
      set({ variantRequest: back });
      try {
        const id =
          r.previous?.kind === "rendition"
            ? await client.call("analyze_rendition", { session, rendition: r.previous.index })
            : await client.call("analyze_variant", {
                session,
                variant: r.previous?.kind === "variant" ? r.previous.index : null,
              });
        set((cur) => (cur.variantRequest === back ? settledRequest(cur, { ...back, session: id }) : {}));
      } catch (e) {
        set((cur) => (cur.variantRequest === back ? settledRequest(cur, r) : {}));
        throw e;
      }
    },

    setBitrateWindow(ms) {
      set({ bitrateWindowMs: ms });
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
            ...(fresh ? { ...sessionReset(), ...keptMpd(s, e.session) } : {}),
            sessionId: e.session,
            session: {
              session: e.session,
              state: e.state,
              error: e.error,
              file: prev?.file ?? null,
              suggested: prev?.suggested ?? null,
            },
          });
          if (closedForGood(get())) set({ mpdView: null, hlsView: null });
          // Pendant la relecture initiale : les événements mis de côté de cette session sont
          // rejoués tout de suite, avant ceux qui suivent (sinon la fin de la relecture les
          // rejouerait après eux, et une valeur plus ancienne réécrirait la plus récente).
          // Ceux d'une session encore inconnue restent de côté.
          if (early !== null && early.length > 0) {
            const held = early;
            early = [];
            for (const h of held) get().applyEvent(h);
          }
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
        case "download":
          // Téléchargement (NET.DL.01, NET.DL.02) : hors session ; l'état le plus avancé est gardé.
          set({ downloads: keepDownloads({ ...s.downloads, [e.info.id]: laterDownload(s.downloads[e.info.id], e.info) }) });
          return;
        default:
          break;
      }
      const session = e.type === "job" ? e.job.session : e.session;
      if (session !== s.sessionId) {
        if (early !== null && (s.sessionId === null || session > s.sessionId)) early.push(e);
        return;
      }
      switch (e.type) {
        case "job":
          set({ jobs: { ...s.jobs, [e.job.job]: laterJob(s.jobs[e.job.job], e.job) } });
          return;
        case "index_progress":
          set({ index: laterIndex(s.index, e.index), published: laterPublished(s.published, e.frames) });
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
        case "tls_insecure":
          // Une marque par hôte, même si le moteur le redit (plusieurs raisons, autre client).
          if (!s.insecureHosts.includes(e.host)) set({ insecureHosts: [...s.insecureHosts, e.host] });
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
      const lifecycle = mergeLifecycle(s.lifecycle, snap.lifecycle.messages);
      // Tâches : celles déjà connues de la session (événements arrivés avant la réponse) sont
      // gardées, chacune à son état le plus avancé (une tâche finie ne redevient pas en cours).
      const jobs: Record<JobId, JobInfo> = fresh ? {} : { ...s.jobs };
      for (const j of snap.jobs?.jobs ?? []) {
        if (j.session === id) jobs[j.job] = laterJob(jobs[j.job], j);
      }
      const progress = fileProgress(snap.session);
      if (fresh) {
        set({ ...sessionReset(), ...keptMpd(s, id), sessionId: id, session: snap.session, jobs, lifecycle, ...progress });
      } else {
        const known = s.session;
        // État de la session : le plus avancé (un `ready` vu par un événement n'est pas écrasé
        // par une relecture partie avant lui).
        const keep = known !== null && SESSION_RANK[known.state] > SESSION_RANK[snap.session.state];
        const session: Session = keep
          ? { ...snap.session, state: known.state, error: known.error, file: snap.session.file ?? known.file }
          : snap.session;
        set({
          session,
          jobs,
          lifecycle,
          ...(progress === null
            ? {}
            : {
                index: laterIndex(s.index, progress.index),
                published: laterPublished(s.published, progress.published),
              }),
        });
      }
      const state = get().session?.state;
      if (id !== null && state === "ready") ensureFirstVideo(id);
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
      const prefs = {
        ...merged,
        recent: capRecent(merged.recent, merged.forgetUrlCredentials),
        fragmentInits: capFragmentInits(merged.fragmentInits, merged.forgetUrlCredentials),
      };
      prefsStorage.save(prefs);
      set({ prefs });
    },

    async reconnect() {
      if (get().connection !== "up") set({ connection: "connecting" });
      const ok = await client.reconnect();
      if (get().connection === "connecting") set({ connection: ok ? "up" : "down" });
      return ok;
    },
  };
  });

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
          if (s.current?.video !== first.video) {
            patch.current = { video: first.video, presIdx: 0 };
            markAutomaticCurrent(patch.current, s.current);
          }
          if (first.video !== s.session?.file?.video) {
            client
              .answer("select_video", { session: id, video: first.video })
              .then(() => store.setState((x) => (x.sessionId === id ? { videoTaken: x.videoTaken + 1 } : x)))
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
  const offConnection = client.onConnection((up, reason) => {
    store.setState({ connection: up ? "up" : (reason ?? "down") });
    if (!up) return;
    store.getState().reloadSettings().catch(logFailure("settings load failed"));
    if (!everUp) {
      everUp = true;
      early = [];
      /** Rejoue les événements mis de côté pendant la relecture initiale. */
      const replay = (): void => {
        const held = early ?? [];
        early = null;
        for (const e of held) store.getState().applyEvent(e);
      };
      client.snapshot().then(
        (snap) => {
          store.getState().applySnapshot(snap);
          replay();
        },
        (e: unknown) => {
          replay();
          logFailure("initial snapshot failed")(e);
        },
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
