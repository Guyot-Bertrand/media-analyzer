// Navigation de la fenêtre « Ouvrir un fichier » (`FileBrowser`) dans le disque local par l'hôte
// (`Host.list`, `Host.home`, `Host.stat`) : dossier courant ou vue des récents, liste lue, entrée
// active, champ de chemin. Dossier de départ : celui de `initialPath`, sinon du 1er récent, sinon
// le dossier personnel ; s'il a disparu, le dossier personnel puis la racine. Une réponse de l'hôte
// arrivée après une autre demande (ou après la fermeture) est ignorée. Le champ reflète le dossier
// courant après chaque navigation, sauf pendant que l'utilisateur tape.
import { useEffect, useRef, useState } from "react";
import type { DirEntry } from "../../api/types";
import { useAppStore, useHost } from "../../store/context";
import { dirOfFile, normDir } from "./model";

/** Étape de la recherche du dossier de départ : un dossier, ou le dossier personnel. */
const HOME = "~home";

export type View = { kind: "dir"; dir: string } | { kind: "recent" };
export type Listing =
  | { kind: "loading" }
  | { kind: "ok"; entries: DirEntry[]; truncated: boolean }
  | { kind: "error"; reason: "missing" | "denied" | "unavailable" };

/** Dossier tel que le champ le montre : avec « / » final. */
function withSlash(dir: string): string {
  return dir === "/" ? "/" : `${dir}/`;
}

export interface FolderNav {
  /** Texte du champ de chemin. */
  value: string;
  view: View | null;
  listing: Listing;
  active: string | null;
  setActive: (name: string | null) => void;
  /** Dossier personnel, une fois lu (raccourci courant quand on y est, même atteint en tapant). */
  homeDir: string | null;
  /** L'utilisateur a tapé dans le champ depuis la dernière navigation : la saisie est gardée. */
  typing: () => boolean;
  /** Saisie dans le champ. */
  edit: (v: string) => void;
  /** La liste prend la main : le bouton « Ouvrir » vaut pour l'entrée active, plus pour la saisie. */
  engage: () => void;
  /** Navigation demandée par l'utilisateur : le champ reprend le dossier. */
  go: (dir: string, select?: string | null) => void;
  goHome: () => void;
  showRecent: () => void;
  /** Chemin saisi validé : un dossier y navigue, un fichier s'ouvre (`onOpen`). */
  submit: (raw: string) => void;
}

export function useFolderNav(initialPath: string, onOpen: (path: string) => void): FolderNav {
  const host = useHost();
  const store = useAppStore();
  const [value, setValue] = useState(initialPath);
  const [view, setView] = useState<View | null>(null);
  const [listing, setListing] = useState<Listing>({ kind: "loading" });
  const [active, setActive] = useState<string | null>(null);
  const [homeDir, setHomeDir] = useState<string | null>(null);
  /** Numéro de la dernière lecture du dossier personnel : une réponse antérieure est périmée. */
  const homeAsked = useRef(0);
  /** Numéro de la dernière demande de dossier : une réponse antérieure est périmée. */
  const asked = useRef(0);
  /** Numéro du dernier chemin saisi validé (lecture de son état par l'hôte). */
  const submitted = useRef(0);
  /** L'utilisateur a tapé dans le champ depuis la dernière navigation : la saisie est gardée. */
  const typing = useRef(initialPath.trim() !== "" && !initialPath.endsWith("/"));

  /**
   * Dossier personnel absolu, `null` s'il est inconnu ou relatif (il dépendrait du dossier courant
   * de l'hôte) ; la dernière réponse demandée devient le raccourci courant.
   */
  const lookupHome = (): Promise<string | null> => {
    const n = ++homeAsked.current;
    return host.home().then((h) => {
      const home = h !== null && h.startsWith("/") ? normDir(h) : null;
      if (n === homeAsked.current) setHomeDir(home);
      return home;
    });
  };

  /** Affiche `dir` ; s'il a disparu (ou est relatif), la suite de `fallback` est essayée. */
  const navigate = (to: string, fallback: readonly string[] = [], select: string | null = null): void => {
    if (!to.startsWith("/") && fallback.length > 0) {
      // L'hôte ne liste que les chemins absolus : étape suivante.
      follow(fallback);
      return;
    }
    const dir = normDir(to);
    const n = ++asked.current;
    setView({ kind: "dir", dir });
    setListing({ kind: "loading" });
    setActive(select);
    if (!typing.current) setValue(withSlash(dir));
    if (!dir.startsWith("/")) {
      // L'hôte ne liste que les chemins absolus.
      setListing({ kind: "error", reason: "missing" });
      return;
    }
    host.list(dir).then(
      (r) => {
        if (n !== asked.current) return;
        if (!r.ok && r.reason === "missing" && fallback.length > 0) {
          follow(fallback);
          return;
        }
        setListing(
          r.ok
            ? { kind: "ok", entries: r.listing.entries, truncated: r.listing.truncated }
            : { kind: "error", reason: r.reason },
        );
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("folder listing failed", e);
        setListing({ kind: "error", reason: "unavailable" });
      },
    );
  };

  /** Premier dossier de `chain` qui existe (le dossier personnel lu à son tour). */
  const follow = (chain: readonly string[]): void => {
    const [first, ...rest] = chain;
    if (first === undefined) return;
    if (first !== HOME) {
      navigate(first, rest);
      return;
    }
    const n = ++asked.current;
    lookupHome().then(
      (home) => {
        if (n !== asked.current) return;
        if (home === null) follow(rest);
        else navigate(home, rest);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("home folder lookup failed", e);
        follow(rest);
      },
    );
  };

  /** Navigation demandée par l'utilisateur : le champ reprend le dossier. */
  const go = (dir: string, select: string | null = null): void => {
    // Un chemin saisi dont l'état est en cours de lecture ne vaut plus.
    ++submitted.current;
    typing.current = false;
    navigate(dir, [], select);
  };

  const goHome = (): void => {
    ++submitted.current;
    typing.current = false;
    const n = ++asked.current;
    lookupHome().then(
      (home) => {
        if (n !== asked.current) return;
        if (home !== null) {
          navigate(home);
          return;
        }
        // Dossier personnel inconnu : dit dans la liste, sans fil d'Ariane (aucun dossier courant).
        setView(null);
        setListing({ kind: "error", reason: "missing" });
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("home folder lookup failed", e);
        setView(null);
        setListing({ kind: "error", reason: "unavailable" });
      },
    );
  };

  const showRecent = (): void => {
    ++asked.current;
    ++submitted.current;
    typing.current = false;
    setView({ kind: "recent" });
    setActive(null);
  };

  // Dossier de départ, une seule fois, à l'ouverture de la fenêtre.
  useEffect(() => {
    const p = initialPath.trim();
    const first = store.getState().prefs.recent[0]?.path;
    const start = p.startsWith("/")
      ? p.endsWith("/")
        ? normDir(p)
        : dirOfFile(p)
      : first?.startsWith("/") === true
        ? dirOfFile(first)
        : null;
    if (start === null) follow([HOME, "/"]);
    else {
      follow([start, HOME, "/"]);
      // Dossier personnel lu dès l'ouverture, pour marquer son raccourci quand on y arrive. Échec :
      // le raccourci n'est simplement pas marqué (il redemandera au clic).
      lookupHome().catch(() => undefined);
    }
    return () => {
      // Démontage : toute réponse en vol est périmée.
      asked.current += 1;
      submitted.current += 1;
      homeAsked.current += 1;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Chemin saisi validé : un dossier y navigue, un fichier s'ouvre. */
  const submit = (raw: string): void => {
    const path = raw.trim();
    if (path === "") return;
    if (path.endsWith("/")) {
      go(normDir(path));
      return;
    }
    const n = ++submitted.current;
    const decide = (isDir: boolean): void => {
      if (n !== submitted.current) return;
      if (isDir) go(path);
      else onOpen(path);
    };
    host.stat(path).then(
      (st) => decide(st !== null && !st.isFile),
      (e: unknown) => {
        // État illisible : le chemin va au moteur, qui dira ce qu'il en est à l'ouverture.
        console.error("typed path stat failed", e);
        decide(false);
      },
    );
  };

  return {
    value,
    view,
    listing,
    active,
    setActive,
    homeDir,
    typing: () => typing.current,
    edit: (v) => {
      typing.current = true;
      setValue(v);
    },
    engage: () => {
      typing.current = false;
    },
    go,
    goHome,
    showRecent,
    submit,
  };
}
