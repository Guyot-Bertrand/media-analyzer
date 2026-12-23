// Ouverture d'un fichier, commune à l'accueil et à l'écran principal : fenêtre d'ouverture (Ctrl+O,
// bouton « Ouvrir… »), requête `open`, puis ce que la session ouverte devient d'après les
// événements du moteur — choix du format (`needs_format`), échec (`failed`, ou rejet de `open`) dit
// par le dialogue d'erreur, fichier prêt ajouté aux récents (taille et date de modification lues par
// `Host.stat`). Une réponse de `open` arrivée après une autre ouverture, ou après qu'une session plus
// récente est apparue, est ignorée. Aucune décision de format ici : le moteur dit `needs_format`.
//
// Application à fenêtre (`Host.kind === "tauri"`, M6b) : « Ouvrir » appelle le dialogue natif (annulé :
// rien) au lieu de la fenêtre d'ouverture ; le fichier passé à la commande (`take_initial_path`), celui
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
// `pickFile` choisit un fichier par la fenêtre d'ouverture (ou le dialogue natif) sans l'ouvrir.
//
// Les dialogues sont modaux : `modal` rend l'écran derrière inerte (et tait ses raccourcis).
import type { FormatChoice, OpenRequest, SessionId } from "@contract";
import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type ReactNode,
} from "react";
import { EngineFailure, TransportFailure, asFailure as toFailure } from "../../api/errors";
import { useShortcuts } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient, useHost } from "../../store/context";
import { folderOf, recentUrlPath, type RecentFile } from "../../store/prefs";
import type { Failure } from "../EmptyState/EmptyState";
import { ErrorDialog } from "../ErrorDialog/ErrorDialog";
import { FileBrowser } from "../FileBrowser/FileBrowser";
import { DropNotice, type Notice } from "./DropNotice";
import { FormatChoiceDialog } from "../FormatChoiceDialog/FormatChoiceDialog";
import { OpenUrlDialog } from "../OpenUrlDialog/OpenUrlDialog";
import { validateUrl } from "../OpenUrlDialog/url";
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
  /** Choisit un fichier sans l'ouvrir (fenêtre d'ouverture partant de `start`, ou dialogue natif). */
  pickFile: (onPick: (path: string) => void, start?: string) => void;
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

function asFailure(e: unknown): Failure {
  // Exception inattendue (ni moteur ni transport) : journalisée avant d'être montrée.
  if (!(e instanceof EngineFailure || e instanceof TransportFailure)) console.error("open failed", e);
  return toFailure(e);
}

/** Élément qui reprend le focus quand un dialogue se ferme sans autre cible (bouton d'ouverture). */
const FOCUS_AFTER = "[data-open-focus]";

/** Durée d'affichage du message d'un dépôt. */
const NOTICE_MS = 6000;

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
  } | null>(null);
  /** Boîte « Ouvrir une URL » affichée. */
  const [urlDialog, setUrlDialog] = useState<{ initial: string } | null>(null);
  /** Chemin dont la réponse de `open` est attendue. */
  const [asking, setAsking] = useState<string | null>(null);
  /** Rejet de `open` (la session n'existe pas). */
  const [rejected, setRejected] = useState<{ error: Failure; path: string; typed?: string } | null>(null);
  /** Fichiers au-dessus de la fenêtre. */
  const [dragging, setDragging] = useState(false);
  /** Message sur un dépôt (fichiers ignorés, dossier refusé). */
  const [notice, setNotice] = useState<Notice | null>(null);
  /** Dialogue natif affiché (un seul à la fois). */
  const picking = useRef(false);
  /** Numéro de la dernière ouverture demandée : une réponse antérieure est périmée. */
  const attempt = useRef(0);
  /** Numéro du dernier dépôt : l'état lu d'un dépôt antérieur est périmé. */
  const drops = useRef(0);
  /** Dernière session ajoutée aux récents. */
  const recorded = useRef<SessionId | null>(null);
  /** Dernière session mémorisée dont les réglages ont été relus. */
  const reloaded = useRef<SessionId | null>(null);

  /** Ouverture de `shown` (ce qui est dit à l'utilisateur) par `call` ; `url` pour une URL. */
  const begin = (shown: string, call: () => Promise<SessionId>, remember: boolean, url?: { shown: string; typed: string }): void => {
    const asked = ++attempt.current;
    setDialog(null);
    setUrlDialog(null);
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
        setOpened({ id, path: shown, remember, ...(url === undefined ? {} : { url: url.shown, typed: url.typed }) });
      },
      (e: unknown) => {
        if (asked !== attempt.current) return;
        setAsking(null);
        setRejected({ error: asFailure(e), path: shown, ...(url === undefined ? {} : { typed: url.typed }) });
      },
    );
  };

  const open = (raw: string, chosen?: FormatChosen): void => {
    const path = raw.trim();
    if (path === "") return;
    const request: OpenRequest =
      chosen === undefined ? { path } : { path, format: chosen.format, remember: chosen.remember };
    begin(path, () => client.call("open", request), chosen?.remember === true);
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

  /** Dialogue d'ouverture natif ; le fichier choisi est ouvert (ou rendu à `pick`), annulé : rien. */
  const pickNative = (pick?: (path: string) => void): void => {
    if (picking.current) return;
    picking.current = true;
    import("../../api/tauri")
      .then(({ pickFile }) => pickFile({ known: t("open-native-known"), all: t("open-show-all") }))
      .then(
        (path) => {
          if (path === null) return;
          if (pick === undefined) latest.current.open(path);
          else pick(path);
        },
        (e: unknown) => setRejected({ error: asFailure(e), path: "" }),
      )
      .finally(() => {
        picking.current = false;
      });
  };

  // Gestionnaires lus par les abonnements, pris une fois : toujours ceux du dernier rendu.
  const latest = useRef({ open, drop });
  useLayoutEffect(() => {
    latest.current = { open, drop };
  });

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

  const closeFile = (): void => {
    const id = store.getState().sessionId;
    if (id === null) return;
    client.call("close", { session: id }).catch((e: unknown) => console.error("close failed", e));
  };

  // Ce que devient la session ouverte par cette page.
  const mine = opened !== null && session?.session === opened.id ? session : null;
  const failure: { error: Failure; path: string; typed?: string } | null =
    rejected ??
    (mine?.state === "failed" && mine.error !== null && opened !== null
      ? { error: new EngineFailure(mine.error), path: opened.path, ...(opened.typed === undefined ? {} : { typed: opened.typed }) }
      : null);
  const needsFormat = mine?.state === "needs_format" && opened !== null ? opened : null;

  // Fichier prêt : ajouté en tête des récents, avec ce que l'hôte en dit (taille, date).
  const readyFile = mine?.state === "ready" ? mine.file : null;
  const url = opened?.url;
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
      record({ path: readyFile.path, size, modifiedMs, openedAt: Date.now() });
    host.stat(readyFile.path).then(
      (st) => (st?.isFile === true ? add(st.size, st.modifiedMs) : add(readyFile.size, null)),
      (e: unknown) => {
        // Date de modification inconnue : seule la taille rendue par le moteur sert de référence.
        console.error("recent file stat failed", e);
        add(readyFile.size, null);
      },
    );
  }, [readyFile, mine, host, store, url]);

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

  const showOpenDialog = (path = ""): void => {
    if (native) pickNative();
    else setDialog({ path });
  };
  const showUrlDialog = (initial = ""): void => setUrlDialog({ initial });
  const pickFile = (onPick: (path: string) => void, start = ""): void => {
    if (native) pickNative(onPick);
    else setDialog({ path: start, pick: onPick });
  };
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
  const modal = dialog !== null || urlDialog !== null || failure !== null || needsFormat !== null;
  useShortcuts([
    { keys: OPEN_SHORTCUT, run: () => showOpenDialog() },
    { keys: OPEN_URL_SHORTCUT, run: () => showUrlDialog() },
  ]);

  // Dialogue fermé sans autre cible du focus (l'élément d'origine a disparu avec l'écran) : bouton
  // d'ouverture.
  const wasModal = useRef(false);
  useEffect(() => {
    if (wasModal.current && !modal && (document.activeElement === null || document.activeElement === document.body)) {
      focusOpenButton();
    }
    wasModal.current = modal;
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
        />
      )}
      {dialog === null && failure === null && needsFormat !== null && mine !== null && (
        <FormatChoiceDialog
          key={needsFormat.id}
          path={needsFormat.path}
          suggested={mine.suggested}
          onOpen={(format, remember) => open(needsFormat.path, { format, remember })}
          onCancel={() => cancelFormat(needsFormat.id)}
        />
      )}
      {dialog === null && failure !== null && (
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
          onRetry={() => {
            closeFailure();
            void store.getState().reconnect();
          }}
        />
      )}
    </OpenFlowContext.Provider>
  );
}
