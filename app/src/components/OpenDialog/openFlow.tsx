// Ouverture d'un fichier, commune à l'accueil et à l'écran principal : fenêtre d'ouverture (Ctrl+O,
// bouton « Ouvrir… »), requête `open`, puis ce que la session ouverte devient d'après les
// événements du moteur — choix du format (`needs_format`), échec (`failed`, ou rejet de `open`) dit
// par le dialogue d'erreur, fichier prêt ajouté aux récents (taille et date de modification lues par
// `Host.stat`). Une réponse de `open` arrivée après une autre ouverture, ou après qu'une session plus
// récente est apparue, est ignorée. Aucune décision de format ici : le moteur dit `needs_format`.
//
// Une seule fenêtre d'ouverture, la nôtre (`FileBrowser`), dans le navigateur comme dans l'application
// à fenêtre (demande du porteur, revue finale de M8b) : menu Fichier, barre d'outils, Ctrl+O, accueil et
// « Parcourir… » d'un fragment l'affichent tous ; elle lit les dossiers par l'hôte (`host_list`).
//
// Application à fenêtre (`Host.kind === "tauri"`, M6b) : le fichier passé à la commande (`take_initial_path`), celui
// d'une 2e commande (`ma-open-path`) et le premier fichier déposé (`ma-drop`) sont ouverts comme un
// chemin ordinaire (le fichier courant est remplacé). Les abonnements précèdent la lecture du fichier
// de la commande : un fichier reçu entre-temps est rendu par elle (il prime sur celui de la commande,
// donné avant lui), jamais ouvert deux fois. Un dépôt de plusieurs fichiers ouvre le premier et le
// dit ; un dossier est refusé et dit ; de deux dépôts rapides, le dernier gagne. Le survol de fichiers
// (`ma-drag`) est rendu aux écrans par `dragging` (surlignage).
//
// URL (M8a, UI.URL.01) : Ctrl+U ou « Ouvrir une URL… » affiche la boîte de saisie (`OpenUrlDialog`),
// `open_url` ouvre l'URL saisie. L'outil sert au diagnostic (décision du porteur du 2026-12-22) :
// l'URL est montrée (barre de titre, message d'erreur) et mémorisée dans les récents telle que
// saisie, identifiants (`user:password@`) et chaîne de requête compris, et se rouvre sans ressaisie ;
// le réglage « Ne pas mémoriser les identifiants dans les récents » retire `user:password@` des
// récents (la rouvrir demande alors de les ressaisir, par Ctrl+U, si le serveur en exige).
//
// Fragment fMP4 ouvert seul (M8b, UI.MP4.FRAG.01) : `setInitSegment` désigne son segment
// d'initialisation (`set_init_segment`, chemin ou URL) ; le moteur rouvre le fragment dans une
// nouvelle session, suivie comme toute session. Accepté, le choix est mémorisé pour le dossier du
// fragment (`prefs.fragmentInits`, URL entière sauf réglage « Ne pas mémoriser les identifiants
// dans les récents », F18) ; refusé, l'échec est rendu à l'appelant (la carte du fragment le dit).
// `pickFile` choisit un fichier par la fenêtre d'ouverture, en mode choix (titre, bouton « Choisir »),
// sans l'ouvrir.
//
// « Télécharger puis ouvrir » (M8c, M8d ; NET.DL.01 à NET.DL.03 ; Ruling 35) : cochée dans « Ouvrir
// une URL », la case rapatrie la ressource (`download_start`) puis l'ouvre comme un fichier local ;
// une URL en `.m3u8` ou `.mpd`, ou une ressource que le moteur lit comme une playlist
// (`download-is-playlist`, `kind` : `hls` ou `dash`), passe par la fenêtre de choix de la copie de ce
// format (`HlsCopyDialog`, `DashCopyDialog`), sans avertissement ; fermer cette fenêtre rend « Ouvrir
// une URL » avec l'URL et la case cochée (Ruling 38 m11 de M8c). Le panneau de progression
// (`DownloadPanel`) suit `Event::Download` (store `downloads`) ; « Annuler » envoie `download_cancel`
// (dès que l'identifiant est connu). Son état est relu (`download_info`) après une coupure de la liaison,
// un `resync` et une annulation : une fin dont l'événement s'est perdu ne laisse pas le panneau ouvert
// pour toujours ; un téléchargement que le moteur ne connaît plus, ou une annulation que la liaison
// perd, ferme le panneau et est dit dans « Ouvrir une URL ». Fini, le fichier ou le manifeste local s'ouvre (`open`) et entre
// aux récents avec l'URL d'origine (`RecentFile.origin`, infobulle) ; une copie aux ressources
// absentes, ou lue en ligne (DASH), garde le panneau ouvert pour le dire. Échec (refus de
// `download_start` ou état `failed`) : « Ouvrir une URL » revient avec l'URL, case cochée (Ruling 31),
// et dit le message du moteur.
//
// « Exporter un diagnostic… » (DIAG.EXPORT.01) : le dialogue est tenu ici, car il sert à l'écran principal, à
// l'accueil et sous un échec d'ouverture (qu'il remplace le temps de l'export). Session et image
// courante sont figées au choix de la commande.
//
// Les dialogues sont modaux : `modal` rend l'écran derrière inerte (et tait ses raccourcis).
import type { DashCopyChoiceView, DownloadDest, DownloadId, FormatChoice, HlsCopyChoice, OpenRequest, SessionId } from "@contract";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type ReactNode,
} from "react";
import { EngineFailure, TransportFailure, asFailure as toFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import { useShortcuts } from "../../hooks/useShortcuts";
import { useApp, useAppStore, useClient, useHost } from "../../store/context";
import { folderOf, recentUrlPath, type RecentFile } from "../../store/prefs";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { restoreFocus } from "../Dialog/modal";
import { DownloadPanel, type CopyKind } from "../DownloadPanel/DownloadPanel";
import { DashCopyDialog } from "../DashCopyDialog/DashCopyDialog";
import { HlsCopyDialog } from "../HlsCopyDialog/HlsCopyDialog";
import { ErrorDialog } from "../ErrorDialog/ErrorDialog";
import { ExportDialog, type ExportSource } from "../ExportDialog/ExportDialog";
import { localFolder } from "../ExportDialog/diagnosticName";
import { FileBrowser } from "../FileBrowser/FileBrowser";
import { DropNotice, type Notice } from "./DropNotice";
import { FormatChoiceDialog } from "../FormatChoiceDialog/FormatChoiceDialog";
import { OpenUrlDialog, type DownloadFailureText } from "../OpenUrlDialog/OpenUrlDialog";
import { isDashUrl, isHlsUrl, validateUrl } from "../OpenUrlDialog/url";
import { OPEN_SHORTCUT, OPEN_URL_SHORTCUT } from "../TitleBar/TitleBar";

/** Format imposé à l'ouverture, et sa mémorisation pour l'extension. */
export interface FormatChosen {
  format: FormatChoice;
  remember: boolean;
}

export interface OpenFlow {
  /** Ouvre `path` (espaces de tête et de fin retirés ; vide : rien). */
  open: (path: string, chosen?: FormatChosen) => void;
  /** Affiche la fenêtre d'ouverture, partant du chemin `path` (son dossier, gardé dans le champ). */
  showOpenDialog: (path?: string) => void;
  /** Ouvre l'URL `url` (`open_url`) ; mal formée : rien. */
  openUrl: (url: string) => void;
  /** Affiche la boîte « Ouvrir une URL ». */
  showUrlDialog: (initial?: string) => void;
  /** Rouvre un récent : l'URL par `open_url`, le fichier par `open`. */
  openRecent: (path: string) => void;
  /** Ferme le fichier ouvert (retour à l'accueil). */
  closeFile: () => void;
  /**
   * Désigne le segment d'initialisation `init` (chemin ou URL) du fragment ouvert seul : se règle
   * quand le moteur a rendu la nouvelle session (choix alors mémorisé pour le dossier du fragment),
   * rejette son refus (le fragment reste ouvert).
   */
  setInitSegment: (init: string) => Promise<void>;
  /** Choisit un fichier sans l'ouvrir (fenêtre d'ouverture en mode choix, partant de `start`). */
  pickFile: (onPick: (path: string) => void, start?: string) => void;
  /** Affiche l'export de diagnostic de la session ouverte, même en échec ; `null` : aucune session. */
  exportDiagnostic: (() => void) | null;
  /** L'export de diagnostic est affiché : un dialogue d'échec lui laisse la place. */
  diagnosing: boolean;
  /** Un dialogue de l'ouverture est affiché : l'écran derrière est inerte. */
  modal: boolean;
  /** Chemin dont l'ouverture est en cours (réponse de `open` attendue, ou session `opening`). */
  opening: string | null;
  /** Des fichiers survolent la fenêtre (application à fenêtre) : la zone de dépôt est surlignée. */
  dragging: boolean;
}

const OpenFlowContext = createContext<OpenFlow | null>(null);

export function useOpenFlow(): OpenFlow {
  const flow = useContext(OpenFlowContext);
  if (flow === null) throw new Error("useOpenFlow hors d'un OpenFlowProvider");
  return flow;
}

/** `null` hors d'un `OpenFlowProvider` (vue montrée seule). */
export function useOptionalOpenFlow(): OpenFlow | null {
  return useContext(OpenFlowContext);
}

function asFailure(e: unknown): Failure {
  // Exception inattendue (ni moteur ni transport) : journalisée avant d'être montrée.
  if (!(e instanceof EngineFailure || e instanceof TransportFailure)) console.error("open failed", e);
  return toFailure(e);
}

/** Élément qui reprend le focus quand un dialogue se ferme sans autre cible (bouton d'ouverture). */
const FOCUS_AFTER = "[data-open-focus]";

/** Choix d'une copie locale, et son format. */
/** `folder` : nom de dossier annoncé par la fenêtre de choix, rendu au lancement. */
type CopyChoice = ({ kind: "hls"; choice: HlsCopyChoice } | { kind: "dash"; choice: DashCopyChoiceView }) & { folder: string | null };

/** Téléchargement suivi par le panneau. */
interface DownloadRun {
  /** Numéro de la demande : une réponse d'une demande antérieure est ignorée. */
  n: number;
  /** Identifiant rendu par `download_start` ; `null` tant qu'il n'a pas répondu. */
  id: DownloadId | null;
  url: string;
  dest: DownloadDest;
  /** Copie locale de ce format ; `null` : ressource seule. */
  copy: CopyKind | null;
  live: boolean;
  /** « Annuler » demandé avant la réponse de `download_start`. */
  cancel: boolean;
}

/** Durée d'affichage du message d'un dépôt. */
const NOTICE_MS = 6000;

/**
 * Genre d'une playlist refusée au téléchargement (`download-is-playlist`), tel que le moteur l'a lu
 * (`kind`) ; `null` pour tout autre échec, ou un genre non dit (jamais deviné d'après l'URL).
 */
function playlistKind(f: Failure): CopyKind | null {
  if (!(f instanceof EngineFailure) || f.error.type !== "download" || f.error.message.id !== "download-is-playlist") return null;
  const kind = f.error.message.params.find(([k]) => k === "kind")?.[1];
  if (kind?.type !== "text") return null;
  return kind.value === "hls" || kind.value === "dash" ? kind.value : null;
}

function focusOpenButton(): void {
  document.querySelector<HTMLElement>(FOCUS_AFTER)?.focus();
}

export function OpenFlowProvider({ children }: { children: ReactNode }): JSX.Element {
  const client = useClient();
  const host = useHost();
  const store = useAppStore();
  const t = useT();
  const native = host.kind === "tauri";
  const session = useApp((s) => s.session);
  const recents = useApp((s) => s.prefs.recent);
  /** Dialogue d'ouverture affiché, avec sa saisie de départ ; `pick` : choix d'un fichier sans l'ouvrir. */
  const [dialog, setDialog] = useState<{ path: string; pick?: (path: string) => void } | null>(null);
  /** Session ouverte par cette page, le chemin demandé, et si le moteur mémorise son format. */
  const [opened, setOpened] = useState<{
    id: SessionId;
    path: string;
    remember: boolean;
    /** URL ouverte, telle que saisie (normalisée ; `path` vaut alors la même chose). */
    url?: string;
    /** URL telle que le moteur l'a reçue (identifiants compris), en mémoire seulement : pré-remplit « Modifier l'URL ». */
    typed?: string;
    /** Fichier téléchargé : URL d'origine (récents, infobulle). */
    origin?: string;
  } | null>(null);
  /**
   * Boîte « Ouvrir une URL » affichée ; `failure` : retour d'un téléchargement en échec ;
   * `checked` : état imposé de la case (retour de la fenêtre de copie HLS) ; `cancelLost` : `failure`
   * a empêché « Annuler » d'atteindre le moteur, le téléchargement peut continuer.
   */
  const [urlDialog, setUrlDialog] = useState<{ initial: string; failure?: Failure; checked?: boolean; cancelLost?: boolean } | null>(null);
  /** Fenêtre de choix d'une copie locale HLS. */
  const [copyDialog, setCopyDialog] = useState<{ kind: CopyKind; url: string; dest: DownloadDest } | null>(null);
  /** Téléchargement en cours (ou fini avec des absents à lire). */
  const [download, setDownload] = useState<DownloadRun | null>(null);
  const downloads = useRef(0);
  /** Élément focalisé à l'ouverture de « Ouvrir une URL » ; rendu à la fin d'un téléchargement. */
  const urlOrigin = useRef<HTMLElement | null>(null);
  /** Élément à refocaliser quand les dialogues du téléchargement se ferment. */
  const downloadOrigin = useRef<HTMLElement | null>(null);
  const failureText = useFailureText();
  /** Chemin dont la réponse de `open` est attendue. */
  const [asking, setAsking] = useState<string | null>(null);
  /** Rejet de `open` (la session n'existe pas). */
  const [rejected, setRejected] = useState<{ error: Failure; path: string; typed?: string } | null>(null);
  /** Fichiers au-dessus de la fenêtre. */
  const [dragging, setDragging] = useState(false);
  /** Message sur un dépôt (fichiers ignorés, dossier refusé). */
  const [notice, setNotice] = useState<Notice | null>(null);
  /** Export de diagnostic affiché. */
  const [diagnostic, setDiagnostic] = useState<{ session: SessionId; source: ExportSource; folder: string | null } | null>(null);
  /** Dernière session ouverte par cette page et son chemin : une session en échec n'en rend aucun. */
  const lastOpened = useRef<{ id: SessionId; path: string } | null>(null);
  /** Numéro de la dernière ouverture demandée : une réponse antérieure est périmée. */
  const attempt = useRef(0);
  /** Numéro du dernier dépôt : l'état lu d'un dépôt antérieur est périmé. */
  const drops = useRef(0);
  /** Dernière session ajoutée aux récents. */
  const recorded = useRef<SessionId | null>(null);
  /** Dernière session mémorisée dont les réglages ont été relus. */
  const reloaded = useRef<SessionId | null>(null);

  /**
   * Ouverture de `shown` (ce qui est dit à l'utilisateur) par `call` ; `url` pour une URL ;
   * `origin` pour un fichier téléchargé.
   */
  const begin = (
    shown: string,
    call: () => Promise<SessionId>,
    remember: boolean,
    url?: { shown: string; typed: string },
    origin?: string,
  ): void => {
    const asked = ++attempt.current;
    setDialog(null);
    setUrlDialog(null);
    setCopyDialog(null);
    setRejected(null);
    setOpened(null);
    setAsking(shown);
    call().then(
      (id) => {
        if (asked !== attempt.current) return;
        setAsking(null);
        // Une session plus récente est déjà apparue : cette réponse ne vaut plus.
        const current = store.getState().sessionId;
        if (current !== null && current > id) return;
        lastOpened.current = { id, path: shown };
        setOpened({
          id,
          path: shown,
          remember,
          ...(url === undefined ? {} : { url: url.shown, typed: url.typed }),
          ...(origin === undefined ? {} : { origin }),
        });
      },
      (e: unknown) => {
        if (asked !== attempt.current) return;
        setAsking(null);
        setRejected({ error: asFailure(e), path: shown, ...(url === undefined ? {} : { typed: url.typed }) });
      },
    );
  };

  const open = (raw: string, chosen?: FormatChosen, origin?: string): void => {
    const path = raw.trim();
    if (path === "") return;
    const request: OpenRequest =
      chosen === undefined ? { path } : { path, format: chosen.format, remember: chosen.remember };
    begin(path, () => client.call("open", request), chosen?.remember === true, undefined, origin);
  };

  /** Lance le téléchargement de `url` (copie locale si `copy`), suivi par le panneau. */
  const startDownload = (url: string, dest: DownloadDest, copy: CopyChoice | null, live: boolean): void => {
    const n = ++downloads.current;
    setUrlDialog(null);
    setCopyDialog(null);
    setDownload({ n, id: null, url, dest, copy: copy?.kind ?? null, live, cancel: false });
    const asked = copy === null ? {} : { [copy.kind]: copy.choice, ...(copy.folder === null ? {} : { folder: copy.folder }) };
    client.call("download_start", { request: { url, dest, ...asked } }).then(
      (id) => {
        if (n !== downloads.current) return;
        setDownload((d) => (d?.n === n ? { ...d, id } : d));
      },
      (e: unknown) => {
        if (n !== downloads.current) return;
        setDownload(null);
        failedDownload(url, dest, copy?.kind ?? null, asFailure(e));
      },
    );
  };

  /**
   * Échec d'un téléchargement : une ressource seule que le moteur lit comme une playlist HLS ou un
   * MPD va à la copie locale de ce format (télécharger une playlist, c'est la copie) ; tout autre échec revient à
   * « Ouvrir une URL ».
   */
  const failedDownload = (url: string, dest: DownloadDest, copy: CopyKind | null, failure: Failure): void => {
    const kind = playlistKind(failure);
    if (copy === null && kind !== null) {
      setUrlDialog(null);
      setCopyDialog({ kind, url, dest });
    } else setUrlDialog({ initial: url, failure });
  };

  /** « Télécharger puis ouvrir » : choix de la copie pour une playlist ou un MPD, sinon la ressource seule. */
  const downloadUrl = (url: string, dest: DownloadDest): void => {
    downloadOrigin.current = urlOrigin.current;
    const kind = isHlsUrl(url) ? "hls" : isDashUrl(url) ? "dash" : null;
    if (kind !== null) {
      setUrlDialog(null);
      setCopyDialog({ kind, url, dest });
    } else startDownload(url, dest, null, false);
  };

  /** Fenêtre de copie fermée : « Ouvrir une URL » revient, URL et case gardées. */
  const closeCopyDialog = (url: string): void => {
    setCopyDialog(null);
    setUrlDialog({ initial: url, checked: true });
  };

  const cancelDownload = (): void => {
    const d = download;
    if (d === null) return;
    if (d.id === null) setDownload({ ...d, cancel: true });
    else cancelRun(d.id);
  };

  const openUrl = (raw: string): void => {
    const checked = validateUrl(raw);
    if (!checked.ok) return;
    // Le moteur reçoit l'URL telle que saisie, l'interface la montre de même (identifiants compris).
    const shown = checked.url;
    begin(shown, () => client.call("open_url", { url: checked.url }), false, { shown, typed: checked.url });
  };

  const openRecent = (path: string): void => {
    const entry = store.getState().prefs.recent.find((r) => r.path === path);
    // URL mémorisée entière : rouverte telle quelle, sans ressaisie.
    if (entry?.kind === "url") openUrl(path);
    else open(path);
  };

  /**
   * Dépôt de fichiers : le premier est ouvert, sauf un dossier. Le dernier demandé gagne : l'état lu
   * d'un dépôt n'ouvre rien si un autre dépôt, ou une autre ouverture, a été demandé entre-temps
   * (deux dépôts rapides n'ouvrent jamais deux fichiers, ni l'ancien après le récent).
   */
  const drop = (paths: string[]): void => {
    const [first, ...others] = paths;
    if (first === undefined) return;
    const n = ++drops.current;
    const asked = attempt.current;
    const live = (): boolean => n === drops.current && asked === attempt.current;
    const go = (): void => {
      latest.current.open(first);
      if (others.length > 0) setNotice({ id: "drop-extra", args: { count: others.length } });
    };
    host.stat(first).then(
      (st) => {
        if (!live()) return;
        if (st !== null && !st.isFile) setNotice({ id: "drop-directory" });
        else go();
      },
      (e: unknown) => {
        // État inconnu : le moteur dira si le fichier s'ouvre.
        console.error("dropped file stat failed", e);
        if (live()) go();
      },
    );
  };

  /**
   * Téléchargement qui ne peut plus être suivi (inconnu du moteur, ou « Annuler » perdu avec la
   * liaison, `cancelLost`) : panneau fermé, échec dit avec l'URL gardée.
   */
  const lostDownload = (id: DownloadId, failure: Failure, cancelLost = false): void => {
    if (download?.id !== id) return;
    setDownload(null);
    setUrlDialog({ initial: download.url, failure, cancelLost });
  };

  // Gestionnaires lus par les abonnements, pris une fois : toujours ceux du dernier rendu.
  const latest = useRef({ open, drop, lostDownload });
  useLayoutEffect(() => {
    latest.current = { open, drop, lostDownload };
  });
  /**
   * Refus du moteur sur le téléchargement `id` : il ne le connaît plus (relancé, ou fini depuis
   * longtemps). Un échec de la liaison est seulement journalisé : la reconnexion relit.
   */
  const refusedRun = useCallback((id: DownloadId, what: string, e: unknown): void => {
    if (e instanceof EngineFailure) latest.current.lostDownload(id, e);
    else console.error(what, e);
  }, []);
  /** Relit l'état du téléchargement `id` : sa fin a pu être perdue avec la liaison. */
  const rereadRun = useCallback(
    (id: DownloadId): void => {
      client.call("download_info", { download: id }).then(
        (read) => store.getState().applyEvent({ type: "download", info: read }),
        (e: unknown) => refusedRun(id, "download read failed", e),
      );
    },
    [client, store, refusedRun],
  );
  /**
   * Annule `id`, puis relit son état : déjà fini, il n'émettrait plus rien. Annulation qui n'atteint
   * pas le moteur (moteur arrêté, autre onglet qui a pris la main : aucune reconnexion ne viendrait) :
   * le panneau, modal, cacherait « Reprendre ici » ; il se ferme.
   */
  const cancelRun = useCallback(
    (id: DownloadId): void => {
      client.call("download_cancel", { download: id }).then(
        () => rereadRun(id),
        (e: unknown) => latest.current.lostDownload(id, asFailure(e), !(e instanceof EngineFailure)),
      );
    },
    [client, rereadRun],
  );
  const downloadDest = useApp((s) => s.prefs.downloadDest);
  const forgetCredentials = useApp((s) => s.prefs.forgetUrlCredentials);
  /** Échec d'un téléchargement, tel que le dialogue d'URL le dit. */
  const downloadFailure = (f: Failure, cancelLost: boolean): DownloadFailureText => {
    const { message, detail } = failureText(f);
    if (!cancelLost) return { message, detail };
    const taken = store.getState().connection === "taken-over";
    // « Reconnecter » n'existe que liaison perdue : un autre échec du transport n'y renvoie pas.
    const down = f instanceof TransportFailure && f.kind === "disconnected";
    const state = taken ? "taken-over" : down ? "down" : "other";
    return { message: taken ? t("download-taken-over") : message, detail: t("download-cancel-lost", { state }) };
  };

  // Application à fenêtre : abonnements aux fichiers, puis fichier de la commande (dans cet ordre).
  useEffect(() => {
    if (!native) return;
    let gone = false;
    let off: (() => void) | null = null;
    import("../../api/tauri")
      .then(async (m) => {
        const un = await m.listenFiles({
          openPath: (p) => latest.current.open(p),
          drop: (p) => latest.current.drop(p),
          drag: setDragging,
        });
        if (gone) {
          un();
          return;
        }
        off = un;
        const initial = await m.takeInitialPath();
        if (initial !== null) latest.current.open(initial);
      })
      .catch((e: unknown) => console.error("native file events failed", e));
    return () => {
      gone = true;
      off?.();
    };
  }, [native]);

  // Message de dépôt : dit quelques secondes.
  useEffect(() => {
    if (notice === null) return;
    const timer = window.setTimeout(() => setNotice(null), NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [notice]);

  // Téléchargement suivi : annulation demandée avant l'identifiant, puis fin (ouverture), échec
  // (retour au dialogue) ou annulation (panneau fermé).
  const runId = download?.id ?? null;
  const pendingCancel = download?.cancel === true;
  const info = useApp((s) => (runId === null ? null : (s.downloads[runId] ?? null)));
  useEffect(() => {
    if (runId !== null && pendingCancel) cancelRun(runId);
  }, [cancelRun, runId, pendingCancel]);
  // Événements perdus (liaison coupée puis rétablie, file du moteur débordée) : état relu tant que la
  // fin n'est pas connue. L'état de liaison donné à l'abonnement même n'est pas un rétablissement.
  const following = runId !== null && (info === null || info.state === "running");
  useEffect(() => {
    if (!following) return;
    let subscribed = false;
    const offConnection = client.onConnection((up) => {
      if (up && subscribed) rereadRun(runId);
    });
    subscribed = true;
    const offEvent = client.onEvent((e) => {
      if (e.type === "resync") rereadRun(runId);
    });
    return () => {
      offConnection();
      offEvent();
    };
  }, [client, following, runId, rereadRun]);
  // Fin vue une fois par téléchargement (pendant le rendu : état dérivé des événements).
  const [seenEnd, setSeenEnd] = useState<DownloadId | null>(null);
  /** Fichier ou manifeste local à ouvrir (fin d'un téléchargement), numéroté. */
  const [toOpen, setToOpen] = useState<{ n: number; path: string; origin: string } | null>(null);
  const end = download !== null && info !== null && info.state !== "running" ? info : null;
  if (download !== null && end !== null && seenEnd !== end.id) {
    setSeenEnd(end.id);
    if (end.state === "done" && end.path !== null) {
      setToOpen({ n: end.id, path: end.path, origin: download.url });
      // Absents à lire, copie lue en ligne, fichiers d'une copie précédente remplacés ou non
      // vérifiés, fichiers abîmés remplacés, fichiers étrangers à la copie : le panneau reste ouvert pour le dire.
      const said = [end.missing.length, end.missing_more, end.online, end.replaced, end.unverified, end.repaired, end.foreign?.length];
      if (said.every((n) => (n ?? 0) === 0)) setDownload(null);
    } else if (end.state === "done") {
      // Fini sans fichier à ouvrir (jamais attendu du moteur) : dit, pas tu (revue M10).
      setDownload(null);
      setUrlDialog({ initial: download.url, failure: new TransportFailure("other", "download done without a path") });
    } else {
      setDownload(null);
      if (end.state === "failed") {
        const failure = end.error === null ? new TransportFailure("other", "download failed without error") : new EngineFailure(end.error);
        failedDownload(download.url, download.dest, download.copy, failure);
      }
    }
  }
  const openedDownload = useRef<number | null>(null);
  useEffect(() => {
    if (toOpen === null || openedDownload.current === toOpen.n) return;
    openedDownload.current = toOpen.n;
    latest.current.open(toOpen.path, undefined, toOpen.origin);
  }, [toOpen]);

  const closeFile = (): void => {
    const id = store.getState().sessionId;
    if (id === null) return;
    client.call("close", { session: id }).catch((e: unknown) => console.error("close failed", e));
  };

  /** Session que le moteur sait encore décrire : ni fermée, ni absente. */
  const described = session !== null && session.state !== "idle" && session.state !== "closed";
  const showDiagnostic = (): void => {
    const s = store.getState();
    if (s.sessionId === null) return;
    const known = lastOpened.current?.id === s.sessionId ? lastOpened.current.path : null;
    setDiagnostic({
      session: s.sessionId,
      // Image courante figée maintenant : celle que le dialogue nomme.
      source: { kind: "diagnostic", ...(s.current === null ? {} : { video: s.current.video, presIdx: s.current.presIdx }) },
      folder: localFolder(s.session?.file?.path ?? known),
    });
  };

  // Ce que devient la session ouverte par cette page.
  const mine = opened !== null && session?.session === opened.id ? session : null;
  const failure: { error: Failure; path: string; typed?: string } | null =
    rejected ??
    (mine?.state === "failed" && mine.error !== null && opened !== null
      ? { error: new EngineFailure(mine.error), path: opened.path, ...(opened.typed === undefined ? {} : { typed: opened.typed }) }
      : null);
  const needsFormat = mine?.state === "needs_format" && opened !== null ? opened : null;
  // Ouverture du fichier téléchargé en échec : le dialogue d'erreur remplace le panneau (un seul
  // dialogue à la fois, revue M6).
  if (failure !== null && download !== null && download.id !== null && seenEnd === download.id) setDownload(null);

  // Fichier prêt : ajouté en tête des récents, avec ce que l'hôte en dit (taille, date).
  const readyFile = mine?.state === "ready" ? mine.file : null;
  const url = opened?.url;
  const origin = opened?.origin;
  useEffect(() => {
    if (readyFile === null || mine === null || recorded.current === mine.session) return;
    recorded.current = mine.session;
    const record = (entry: RecentFile): void => {
      const s = store.getState();
      s.updatePrefs({ recent: [entry, ...s.prefs.recent.filter((r) => r.path !== entry.path)] });
    };
    // URL : mémorisée entière (sans `user:pass@` si le réglage le demande, `capRecent`), sans
    // lecture de l'hôte (ni taille ni date).
    if (url !== undefined) {
      record({ path: recentUrlPath(url, store.getState().prefs.forgetUrlCredentials), size: null, modifiedMs: null, openedAt: Date.now(), kind: "url" });
      return;
    }
    const add = (size: number | null, modifiedMs: number | null): void =>
      record({ path: readyFile.path, size, modifiedMs, openedAt: Date.now(), ...(origin === undefined ? {} : { origin }) });
    host.stat(readyFile.path).then(
      (st) => (st?.isFile === true ? add(st.size, st.modifiedMs) : add(readyFile.size, null)),
      (e: unknown) => {
        // Date de modification inconnue : seule la taille rendue par le moteur sert de référence.
        console.error("recent file stat failed", e);
        add(readyFile.size, null);
      },
    );
  }, [readyFile, mine, host, store, url, origin]);

  // URL ouverte malgré une erreur de certificat (NET.TLS.02) : son récent porte la pastille
  // « certificat ignoré » (relevé du moteur pour la session ouverte, arrivé avant ou après son ajout).
  const insecure = useApp((s) => mine !== null && s.sessionId === mine.session && s.insecureHosts.length > 0);
  useEffect(() => {
    if (!insecure || url === undefined || readyFile === null) return;
    const s = store.getState();
    const path = recentUrlPath(url, s.prefs.forgetUrlCredentials);
    const entry = s.prefs.recent.find((r) => r.path === path);
    if (entry === undefined || entry.insecureTls === true) return;
    s.updatePrefs({ recent: s.prefs.recent.map((r) => (r === entry ? { ...r, insecureTls: true } : r)) });
  }, [insecure, url, readyFile, store]);

  // Format mémorisé par le moteur à l'ouverture : les réglages du store, devenus périmés, sont
  // relus (ce qu'ils affichent, et la base de la prochaine écriture).
  const rememberedReady = mine?.state === "ready" && opened?.remember === true ? mine.session : null;
  useEffect(() => {
    if (rememberedReady === null || reloaded.current === rememberedReady) return;
    reloaded.current = rememberedReady;
    store.getState().reloadSettings().catch((e: unknown) => console.error("settings reload failed", e));
  }, [rememberedReady, store]);

  const closeFailure = (): void => {
    setRejected(null);
    setOpened(null);
  };

  const cancelFormat = (id: SessionId): void => {
    setOpened(null);
    // La session reste « format à choisir » jusqu'à sa fermeture : fermée, l'accueil reste seul.
    client.call("close", { session: id }).catch((e: unknown) => console.error("close failed", e));
  };

  const showOpenDialog = (path = ""): void => setDialog({ path });
  const showUrlDialog = (initial = ""): void => {
    const a = document.activeElement;
    urlOrigin.current = a instanceof HTMLElement && a !== document.body ? a : null;
    setUrlDialog({ initial });
  };
  const pickFile = (onPick: (path: string) => void, start = ""): void => setDialog({ path: start, pick: onPick });
  const setInitSegment = async (init: string): Promise<void> => {
    const s = store.getState();
    const session = s.sessionId;
    const fragment = s.session?.file?.path ?? null;
    if (session === null || fragment === null) return;
    await client.call("set_init_segment", { session, init });
    // Accepté : proposé aux fragments du même dossier, après la suggestion du moteur (identifiants retirés à
    // l'écriture si le réglage le demande, `updatePrefs`).
    const p = store.getState();
    p.updatePrefs({ fragmentInits: [{ folder: folderOf(fragment), init }, ...p.prefs.fragmentInits] });
  };
  const modal =
    dialog !== null || urlDialog !== null || failure !== null || needsFormat !== null || copyDialog !== null || download !== null;
  useShortcuts([
    { keys: OPEN_SHORTCUT, run: () => showOpenDialog() },
    { keys: OPEN_URL_SHORTCUT, run: () => showUrlDialog() },
  ]);

  // Dialogue fermé sans autre cible du focus (l'élément d'origine a disparu avec l'écran) : bouton
  // d'ouverture. Sauf après un choix de fichier (« Parcourir… ») : son bouton, resté à l'écran,
  // reprend le focus quand l'écran redevient actif (`restoreFocus`).
  const wasModal = useRef(false);
  const lastPick = useRef(false);
  useEffect(() => {
    if (dialog !== null) lastPick.current = dialog.pick !== undefined;
  }, [dialog]);
  useEffect(() => {
    const lost = document.activeElement === null || document.activeElement === document.body;
    const origin = downloadOrigin.current;
    if (wasModal.current && !modal && origin !== null) {
      // Fin d'un téléchargement : l'élément d'où « Ouvrir une URL » a été ouvert, sinon le bouton
      // d'ouverture.
      downloadOrigin.current = null;
      if (lost && origin.isConnected) restoreFocus(origin);
      else if (lost) focusOpenButton();
    } else if (wasModal.current && !modal && !lastPick.current && lost) {
      focusOpenButton();
    }
    wasModal.current = modal;
    if (!modal) lastPick.current = false;
  }, [modal]);

  // Ouverture en cours : réponse attendue, ou session rendue mais pas encore vue (ou `opening`) ;
  // une session plus récente y met fin.
  const seen = session?.session ?? null;
  const waiting =
    opened !== null && (seen === null || seen < opened.id || (mine !== null && mine.state === "opening"));
  const opening = asking ?? (waiting ? opened.path : null);
  const value: OpenFlow = {
    open,
    showOpenDialog,
    openUrl,
    showUrlDialog,
    openRecent,
    closeFile,
    setInitSegment,
    pickFile,
    exportDiagnostic: described ? showDiagnostic : null,
    diagnosing: diagnostic !== null,
    modal,
    opening,
    dragging,
  };
  return (
    <OpenFlowContext.Provider value={value}>
      {children}
      {notice !== null && <DropNotice notice={notice} onClose={() => setNotice(null)} />}
      {dialog !== null && (
        <FileBrowser
          initialPath={dialog.path}
          purpose={dialog.pick === undefined ? "open" : "pick-init"}
          onOpen={(p) => {
            const pick = dialog.pick;
            if (pick === undefined) open(p);
            else {
              setDialog(null);
              pick(p);
            }
          }}
          onClose={() => setDialog(null)}
        />
      )}
      {urlDialog !== null && dialog === null && (
        <OpenUrlDialog
          recents={recents}
          initial={urlDialog.initial}
          onOpen={openUrl}
          onClose={() => setUrlDialog(null)}
          downloadDest={downloadDest}
          // Cochée au retour d'un échec de téléchargement (Ruling 31), et de la fenêtre de copie
          // (Ruling 38 m11).
          downloadChecked={urlDialog.checked ?? urlDialog.failure !== undefined}
          failure={urlDialog.failure === undefined ? null : downloadFailure(urlDialog.failure, urlDialog.cancelLost === true)}
          onDestChange={(d) => store.getState().updatePrefs({ downloadDest: d })}
          onDownload={downloadUrl}
          forgetCredentials={forgetCredentials}
        />
      )}
      {copyDialog?.kind === "hls" && (
        <HlsCopyDialog
          url={copyDialog.url}
          dest={copyDialog.dest}
          onStart={(choice, live, folder) => startDownload(copyDialog.url, copyDialog.dest, { kind: "hls", choice, folder }, live)}
          onClose={() => closeCopyDialog(copyDialog.url)}
        />
      )}
      {copyDialog?.kind === "dash" && (
        <DashCopyDialog
          url={copyDialog.url}
          dest={copyDialog.dest}
          onStart={(choice, live, folder) => startDownload(copyDialog.url, copyDialog.dest, { kind: "dash", choice, folder }, live)}
          onClose={() => closeCopyDialog(copyDialog.url)}
        />
      )}
      {download !== null && (
        <DownloadPanel
          url={download.url}
          info={info}
          copy={download.copy}
          live={download.live}
          onCancel={cancelDownload}
          onClose={() => setDownload(null)}
        />
      )}
      {dialog === null && diagnostic === null && failure === null && needsFormat !== null && mine !== null && (
        <FormatChoiceDialog
          key={needsFormat.id}
          path={needsFormat.path}
          suggested={mine.suggested}
          onOpen={(format, remember) => open(needsFormat.path, { format, remember })}
          onCancel={() => cancelFormat(needsFormat.id)}
        />
      )}
      {diagnostic !== null && (
        <ExportDialog session={diagnostic.session} source={diagnostic.source} folder={diagnostic.folder} onClose={() => setDiagnostic(null)} />
      )}
      {dialog === null && diagnostic === null && failure !== null && (
        <ErrorDialog
          error={failure.error}
          {...(failure.path === "" ? {} : { path: failure.path })}
          onClose={closeFailure}
          // Échec d'une URL : la boîte « Ouvrir une URL » revient, pré-remplie de la saisie (gardée en mémoire).
          {...(failure.typed === undefined ? {} : { chooseUrl: true })}
          onChooseFile={() => {
            closeFailure();
            if (failure.typed === undefined) showOpenDialog(failure.path);
            else showUrlDialog(failure.typed);
          }}
          // Ouverture refusée : aucune session à décrire.
          onDiagnostic={rejected === null ? showDiagnostic : null}
          onRetry={() => {
            closeFailure();
            void store.getState().reconnect();
          }}
        />
      )}
    </OpenFlowContext.Provider>
  );
}
