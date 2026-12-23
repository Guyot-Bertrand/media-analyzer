// Fenêtre « Ouvrir un fichier » (spec 2026-12-15 §1, UI.OPEN.01) : navigation dans le disque local
// par l'hôte (`useFolderNav`). En haut le champ de chemin avec autocomplétion (`PathField`), puis le
// fil d'Ariane du dossier courant ; à gauche les raccourcis (dossier personnel, récents, racine) ;
// au centre la liste triable (`FileList`), filtrée par défaut sur les formats ouvrables (cases
// « Tous les fichiers », « Fichiers cachés », gardées dans les préférences). Focus piégé, rendu à
// l'élément d'origine à la fermeture.
//
// `purpose` : « open » ouvre le fichier choisi ; « pick-init » le choisit sans l'ouvrir (segment
// d'initialisation d'un fragment, « Parcourir… ») : titre, aide et bouton « Choisir » propres.
import { useEffect, useId, useMemo, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import type { DirEntry } from "../../api/types";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { Icon } from "../TitleBar/icons";
import { Tooltip } from "../Tooltip/Tooltip";
import { FileList } from "./FileList";
import { crumbs, joinPath, parentOf, sortEntries, visibleEntries, type Sort, type SortKey } from "./model";
import { PathField } from "./PathField";
import { useFolderNav } from "./useFolderNav";
import "./FileBrowser.css";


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
  purpose = "open",
  onOpen,
  onClose,
}: {
  /** Chemin de départ (celui d'un échec, à corriger) : la fenêtre part de son dossier. */
  initialPath?: string;
  /** Ouvrir le fichier choisi, ou le choisir comme segment d'initialisation (sans l'ouvrir). */
  purpose?: "open" | "pick-init";
  onOpen: (path: string) => void;
  onClose: () => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const pick = purpose === "pick-init";
  const store = useAppStore();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const recents = useApp((s) => s.prefs.recent);
  const showAll = useApp((s) => s.prefs.openShowAll);
  const showHidden = useApp((s) => s.prefs.openShowHidden);
  const extensions = useApp((s) => s.settings?.formats.extensions ?? NO_EXTENSIONS);

  const nav = useFolderNav(initialPath, onOpen);
  const { value, view, listing, active, setActive, homeDir, go, goHome, showRecent, submit } = nav;
  const [sort, setSort] = useState<Sort>({ key: "name", descending: false });

  // Focus dans le champ à l'ouverture, rendu à l'élément d'origine à la fermeture (s'il est encore
  // là).
  useEffect(() => {
    const before = document.activeElement;
    field.current?.focus();
    return () => restoreFocus(before);
  }, []);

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

  const onSort = (key: SortKey): void =>
    setSort((s) => (s.key === key ? { key, descending: !s.descending } : { key, descending: false }));

  /** Bouton « Ouvrir » : la saisie si l'utilisateur a tapé, sinon l'entrée active. */
  const openChosen = (): void => {
    const entry = rows.find((r) => r.name === active) ?? rows[0];
    if (nav.typing() || entry === undefined) submit(value);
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
          {t(pick ? "open-dlg-title-init" : "open-dlg-title")}
        </span>
        <span id={`${id}-hint`} className="fb-hint">
          {t(pick ? "open-dlg-hint-init" : "open-dlg-hint")}
        </span>
        <PathField
          value={value}
          inputRef={field}
          onEdit={nav.edit}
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
              onEngage={nav.engage}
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
          <Tooltip content={t(pick ? "open-dlg-choose-tip" : "open-dlg-open-tip")}>
            <button type="button" className="button button-primary" data-testid="open-dlg-action" onClick={openChosen}>
              {t(pick ? "open-dlg-choose" : "open-dlg-open")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
