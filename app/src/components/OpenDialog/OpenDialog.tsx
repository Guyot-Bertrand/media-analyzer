// Dialogue d'ouverture (M6a, sans dialogue natif) : saisie du chemin d'un fichier, autocomplétion
// par les entrées du dossier (`Host.complete`), Entrée pour ouvrir. Champ en `combobox` et
// propositions en `listbox` (`aria-activedescendant`) : flèches pour choisir, Entrée pour compléter
// (dossier) ou ouvrir (fichier), Échap replie la liste puis ferme le dialogue. Une proposition
// arrivée après une autre saisie est ignorée ; un échec de la complétion est dit sous le champ.
// Focus piégé, rendu à l'élément d'origine à la fermeture.
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useT } from "../../i18n/I18nProvider";
import { useHost } from "../../store/context";
import { dirOf } from "../ExportDialog/ExportDialog";
import { Tooltip } from "../Tooltip/Tooltip";
import { trapTab } from "./trap";
import "./OpenDialog.css";

/** Entrée proposée : chemin complet (« / » final pour un dossier). */
interface Suggestion {
  path: string;
  isDir: boolean;
}

export function OpenDialog({
  initialPath = "",
  onOpen,
  onClose,
}: {
  /** Saisie de départ (chemin d'un échec, pour le corriger). */
  initialPath?: string;
  onOpen: (path: string) => void;
  onClose: () => void;
}): JSX.Element {
  const t = useT();
  const host = useHost();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState(initialPath);
  const [suggestions, setSuggestions] = useState<Suggestion[]>([]);
  const [expanded, setExpanded] = useState(false);
  const [active, setActive] = useState(-1);
  const [completionFailed, setCompletionFailed] = useState(false);
  /** Numéro de la dernière saisie : une complétion d'une saisie antérieure est périmée. */
  const asked = useRef(0);

  // Focus dans le champ à l'ouverture ; rendu à l'élément d'origine à la fermeture (s'il est
  // encore là).
  useEffect(() => {
    const before = document.activeElement;
    field.current?.focus();
    return () => {
      // Démontage : toute complétion en vol est périmée.
      asked.current += 1;
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, []);

  const complete = (prefix: string): void => {
    const n = ++asked.current;
    // Propositions et échec de la saisie précédente retirés : jamais pris pour la nouvelle (champ
    // vidé compris).
    setSuggestions([]);
    setCompletionFailed(false);
    setExpanded(false);
    setActive(-1);
    if (prefix === "") return;
    host.complete(prefix).then(
      (entries) => {
        if (n !== asked.current) return;
        const dir = dirOf(prefix);
        setSuggestions(
          entries.map((e) => ({ path: `${dir}${e.name}${e.isDir ? "/" : ""}`, isDir: e.isDir })),
        );
        setExpanded(entries.length > 0);
        setActive(-1);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("path completion failed", e);
        setSuggestions([]);
        setExpanded(false);
        setActive(-1);
        setCompletionFailed(true);
      },
    );
  };

  const edit = (v: string): void => {
    setValue(v);
    complete(v);
  };

  /** Proposition retenue : un dossier complète la saisie, un fichier s'ouvre. */
  const choose = (s: Suggestion): void => {
    if (s.isDir) {
      edit(s.path);
      field.current?.focus();
    } else {
      onOpen(s.path);
    }
  };

  const onFieldKey = (e: KeyboardEvent<HTMLInputElement>): void => {
    const n = suggestions.length;
    switch (e.key) {
      case "ArrowDown":
        if (n === 0) return;
        e.preventDefault();
        setExpanded(true);
        setActive((a) => (a + 1) % n);
        return;
      case "ArrowUp":
        if (n === 0) return;
        e.preventDefault();
        setExpanded(true);
        setActive((a) => (a <= 0 ? n - 1 : a - 1));
        return;
      case "Enter": {
        e.preventDefault();
        const s = expanded ? suggestions[active] : undefined;
        if (s !== undefined) choose(s);
        else if (value.trim() !== "") onOpen(value);
        return;
      }
      case "Escape":
        if (!expanded) return;
        // Liste repliée ; le dialogue reste ouvert.
        e.preventDefault();
        e.stopPropagation();
        setExpanded(false);
        setActive(-1);
        return;
      default:
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    trapTab(e, dialog.current);
  };

  const listId = `${id}-list`;
  const optionId = (i: number): string => `${id}-opt-${i}`;
  const shown = expanded && suggestions.length > 0;

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        aria-describedby={`${id}-hint`}
        className="open-dialog"
        data-testid="open-dialog"
        onKeyDown={onKeyDown}
      >
        <span id={`${id}-title`} className="open-dialog-title">
          {t("open-dlg-title")}
        </span>
        <span id={`${id}-hint`} className="open-dialog-hint">
          {t("open-dlg-hint")}
        </span>
        <label className="open-dialog-label" htmlFor={`${id}-path`}>
          {t("open-path-label")}
        </label>
        <div className="open-dialog-combo">
          <Tooltip content={t("open-path-tip")}>
            <input
              ref={field}
              id={`${id}-path`}
              type="text"
              role="combobox"
              className="open-path mono"
              data-testid="open-path"
              placeholder={t("open-path-placeholder")}
              aria-autocomplete="list"
              aria-expanded={shown}
              aria-controls={listId}
              aria-activedescendant={shown && active >= 0 ? optionId(active) : undefined}
              spellCheck={false}
              autoComplete="off"
              value={value}
              onChange={(e) => edit(e.currentTarget.value)}
              onKeyDown={onFieldKey}
            />
          </Tooltip>
          <ul
            id={listId}
            role="listbox"
            aria-label={t("open-dlg-suggestions")}
            className="open-dialog-list"
            data-testid="open-suggestions"
            hidden={!shown}
          >
            {suggestions.map((s, i) => (
              <li
                key={s.path}
                id={optionId(i)}
                role="option"
                aria-selected={i === active}
                className={s.isDir ? "open-dialog-option mono is-dir" : "open-dialog-option mono"}
                // Le focus reste dans le champ (`aria-activedescendant`).
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => choose(s)}
              >
                {s.path}
              </li>
            ))}
          </ul>
        </div>
        {completionFailed && (
          <span className="open-dialog-failed" role="status" data-testid="open-completion-failed">
            {t("open-dlg-completion-failed")}
          </span>
        )}
        <div className="open-dialog-actions">
          <Tooltip content={t("open-dlg-cancel-tip")}>
            <button type="button" className="button button-secondary" onClick={onClose}>
              {t("action-cancel")}
            </button>
          </Tooltip>
          <Tooltip content={t("open-dlg-open-tip")}>
            <button
              type="button"
              className="button button-primary"
              aria-disabled={value.trim() === "" || undefined}
              onClick={() => {
                if (value.trim() !== "") onOpen(value);
              }}
            >
              {t("open-dlg-open")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
