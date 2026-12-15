// Fenêtre « Ouvrir un fichier » (spec 2026-12-15 §1, UI.OPEN.01) : navigation dans le disque local
// par l'hôte (`Host.list`, `Host.home`). En haut le champ de chemin avec autocomplétion
// (`PathField`), puis le fil d'Ariane du dossier courant ; à gauche les raccourcis (dossier
// personnel, récents, racine) ; au centre la liste triable (`FileList`), filtrée par défaut sur les
// formats ouvrables (cases « Tous les fichiers », « Fichiers cachés », gardées dans les
// préférences). Dossier de départ : celui de `initialPath`, sinon du 1er récent, sinon le dossier
// personnel ; s'il a disparu, le dossier personnel puis la racine. Une réponse de l'hôte arrivée
// après une autre demande est ignorée. Le champ reflète le dossier courant après chaque
// navigation, sauf pendant que l'utilisateur tape. Focus piégé, rendu à l'élément d'origine à la
// fermeture.
import { useEffect, useId, useMemo, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import type { DirEntry } from "../../api/types";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useHost } from "../../store/context";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { Icon } from "../TitleBar/icons";
import { Tooltip } from "../Tooltip/Tooltip";
import { FileList } from "./FileList";
import { crumbs, dirOfFile, joinPath, normDir, parentOf, sortEntries, visibleEntries, type Sort, type SortKey } from "./model";
import { PathField } from "./PathField";
import "./FileBrowser.css";

/** Étape de la recherche du dossier de départ : un dossier, ou le dossier personnel. */
const HOME = "~home";

type View = { kind: "dir"; dir: string } | { kind: "recent" };
type Listing =
  | { kind: "loading" }
  | { kind: "ok"; entries: DirEntry[]; truncated: boolean }
  | { kind: "error"; reason: "missing" | "denied" | "unavailable" };

/** Dossier tel que le champ le montre : avec « / » final. */
function withSlash(dir: string): string {
  return dir === "/" ? "/" : `${dir}/`;
}

/** Raccourci de la colonne de gauche. */
function Place({
  kind,
  current,
  onClick,
}: {
  kind: "home" | "recent" | "root";
  current: boolean;
  onClick: () => void;
}): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t(`open-${kind}-tip`)}>
      <button type="button" className="fb-place" data-testid={`open-${kind}`} aria-current={current || undefined} onClick={onClick}>
        <Icon name={kind} size={14} />
        {t(`open-${kind}`)}
      </button>
    </Tooltip>
  );
}

const NO_EXTENSIONS: Readonly<Record<string, unknown>> = {};

export function FileBrowser({
  initialPath = "",
  onOpen,
  onClose,
}: {
  /** Chemin de départ (celui d'un échec, à corriger) : la fenêtre part de son dossier. */
  initialPath?: string;
  onOpen: (path: string) => void;
  onClose: () => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const host = useHost();
  const store = useAppStore();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const recents = useApp((s) => s.prefs.recent);
  const showAll = useApp((s) => s.prefs.openShowAll);
  const showHidden = useApp((s) => s.prefs.openShowHidden);
  const extensions = useApp((s) => s.settings?.formats.extensions ?? NO_EXTENSIONS);

  const [value, setValue] = useState(initialPath);
  const [view, setView] = useState<View | null>(null);
  const [listing, setListing] = useState<Listing>({ kind: "loading" });
  const [sort, setSort] = useState<Sort>({ key: "name", descending: false });
  const [active, setActive] = useState<string | null>(null);
  /** Dossier personnel, une fois lu (raccourci courant quand on y est, même atteint en tapant). */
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

  // Dossier de départ ; focus dans le champ à l'ouverture, rendu à l'élément d'origine à la
  // fermeture (s'il est encore là).
  useEffect(() => {
    const before = document.activeElement;
    field.current?.focus();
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
      restoreFocus(before);
    };
    // Une seule fois, à l'ouverture de la fenêtre.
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

  const remembered = useMemo(() => Object.keys(extensions), [extensions]);
  const recentRows = useMemo(
    () => recents.map((r): DirEntry => ({ name: r.path, isDir: false, size: r.size, modifiedMs: r.modifiedMs })),
    [recents],
  );
  const rows = useMemo(() => {
    if (view?.kind === "recent") return sortEntries(recentRows, sort);
    if (listing.kind !== "ok") return [];
    return sortEntries(visibleEntries(listing.entries, { showAll, showHidden, remembered }), sort);
  }, [view, recentRows, listing, showAll, showHidden, remembered, sort]);

  const dir = view?.kind === "dir" ? view.dir : null;

  const activate = (entry: DirEntry): void => {
    if (view?.kind === "recent") onOpen(entry.name);
    else if (dir === null) return;
    else if (entry.isDir) go(joinPath(dir, entry.name));
    else onOpen(joinPath(dir, entry.name));
  };

  const up = (): void => {
    if (dir === null) return;
    const parent = parentOf(dir);
    if (parent !== null) go(parent, dir.slice(dir.lastIndexOf("/") + 1));
  };

  /** La liste prend la main : le bouton « Ouvrir » vaut pour l'entrée active, plus pour la saisie. */
  const engage = (): void => {
    typing.current = false;
  };

  const onSort = (key: SortKey): void =>
    setSort((s) => (s.key === key ? { key, descending: !s.descending } : { key, descending: false }));

  /** Bouton « Ouvrir » : la saisie si l'utilisateur a tapé, sinon l'entrée active. */
  const openChosen = (): void => {
    const entry = rows.find((r) => r.name === active) ?? rows[0];
    if (typing.current || entry === undefined) submit(value);
    else activate(entry);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    trapTab(e, dialog.current);
  };

  const recentView = view?.kind === "recent";
  const message =
    recentView || listing.kind !== "error"
      ? null
      : t(listing.reason === "missing" ? "open-list-missing" : listing.reason === "denied" ? "open-list-denied" : "open-list-unavailable");
  const empty =
    message === null && rows.length === 0 && (recentView || listing.kind === "ok")
      ? t(recentView ? "open-recent-empty" : "open-list-empty")
      : null;

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        aria-describedby={`${id}-hint`}
        className="fb"
        data-testid="open-dialog"
        onKeyDown={onKeyDown}
      >
        <span id={`${id}-title`} className="fb-title">
          {t("open-dlg-title")}
        </span>
        <span id={`${id}-hint`} className="fb-hint">
          {t("open-dlg-hint")}
        </span>
        <PathField
          value={value}
          inputRef={field}
          onEdit={(v) => {
            typing.current = true;
            setValue(v);
          }}
          onSubmit={submit}
          onOpenFile={onOpen}
        />
        {dir !== null && (
          <nav className="fb-crumbs" aria-label={t("open-crumbs-label")}>
            {crumbs(dir).map((c, i, all) => (
              <Tooltip key={c.path} content={t("open-crumb-tip", { path: c.path })}>
                <button
                  type="button"
                  className="fb-crumb mono"
                  aria-current={i === all.length - 1 ? "location" : undefined}
                  onClick={() => go(c.path)}
                >
                  {c.label}
                </button>
              </Tooltip>
            ))}
          </nav>
        )}
        <div className="fb-body">
          <div className="fb-places" role="group" aria-label={t("open-places-label")}>
            <Place kind="home" current={dir !== null && dir === homeDir} onClick={goHome} />
            <Place kind="recent" current={recentView} onClick={showRecent} />
            <Place kind="root" current={dir === "/"} onClick={() => go("/")} />
          </div>
          <div className="fb-main">
            <FileList
              rows={rows}
              label={t(recentView ? "open-recent-list-label" : "open-list-label")}
              sort={sort}
              onSort={onSort}
              active={active}
              onActive={setActive}
              onActivate={activate}
              onUp={up}
              onEngage={engage}
              busy={!recentView && listing.kind === "loading"}
            />
            {message !== null && (
              <span className="fb-message is-error" role="status" data-testid="open-list-error">
                {message}
              </span>
            )}
            {empty !== null && (
              <span className="fb-message" data-testid="open-list-empty">
                {empty}
              </span>
            )}
            {!recentView && listing.kind === "ok" && listing.truncated && (
              <span className="fb-message is-warn" role="status" data-testid="open-truncated">
                {t("open-list-truncated")}
              </span>
            )}
          </div>
        </div>
        <div className="fb-footer">
          <Tooltip content={t("open-show-all-tip")}>
            <label className="fb-check">
              <input
                type="checkbox"
                data-testid="open-show-all"
                checked={showAll}
                onChange={(e) => store.getState().updatePrefs({ openShowAll: e.currentTarget.checked })}
              />
              {t("open-show-all")}
            </label>
          </Tooltip>
          <Tooltip content={t("open-show-hidden-tip")}>
            <label className="fb-check">
              <input
                type="checkbox"
                data-testid="open-show-hidden"
                checked={showHidden}
                onChange={(e) => store.getState().updatePrefs({ openShowHidden: e.currentTarget.checked })}
              />
              {t("open-show-hidden")}
            </label>
          </Tooltip>
          <span className="fb-spacer" />
          <Tooltip content={t("open-dlg-cancel-tip")}>
            <button type="button" className="button button-secondary" onClick={onClose}>
              {t("action-cancel")}
            </button>
          </Tooltip>
          <Tooltip content={t("open-dlg-open-tip")}>
            <button type="button" className="button button-primary" onClick={openChosen}>
              {t("open-dlg-open")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
