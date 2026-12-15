// Champ de chemin de la fenêtre d'ouverture, avec autocomplétion par les entrées du dossier
// (`Host.complete`). Champ en `combobox` et propositions en `listbox` (`aria-activedescendant`) :
// flèches pour choisir, Entrée pour compléter (dossier) ou ouvrir (fichier), Échap replie la liste
// (puis, liste repliée, ferme la fenêtre). Une proposition arrivée après une autre saisie est
// ignorée ; un échec de la complétion est dit sous le champ. Les propositions ne valent que pour
// la saisie qui les a demandées : un chemin posé par la navigation les retire.
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent, type Ref } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useHost } from "../../store/context";
import { dirOf } from "../ExportDialog/ExportDialog";
import { Tooltip } from "../Tooltip/Tooltip";

/** Entrée proposée : chemin complet (« / » final pour un dossier). */
interface Suggestion {
  path: string;
  isDir: boolean;
}

/** Propositions (ou leur échec) pour la saisie `prefix`. */
interface Completion {
  prefix: string;
  items: Suggestion[];
  failed: boolean;
}

export function PathField({
  value,
  inputRef,
  onEdit,
  onSubmit,
  onOpenFile,
}: {
  value: string;
  inputRef: Ref<HTMLInputElement>;
  /** Saisie de l'utilisateur (frappe, proposition de dossier retenue). */
  onEdit: (value: string) => void;
  /** Entrée sans proposition active : chemin saisi, dossier ou fichier. */
  onSubmit: (value: string) => void;
  /** Proposition de fichier retenue. */
  onOpenFile: (path: string) => void;
}): JSX.Element {
  const t = useT();
  const host = useHost();
  const id = useId();
  const [completion, setCompletion] = useState<Completion>({ prefix: "", items: [], failed: false });
  const [expanded, setExpanded] = useState(false);
  const [active, setActive] = useState(-1);
  /** Numéro de la dernière saisie : une complétion d'une saisie antérieure est périmée. */
  const asked = useRef(0);

  useEffect(
    () => () => {
      // Démontage : toute complétion en vol est périmée.
      asked.current += 1;
    },
    [],
  );

  // Propositions de la saisie affichée seulement (un chemin posé par la navigation n'en a pas).
  const current = completion.prefix === value;
  const suggestions = current ? completion.items : [];
  const failed = current && completion.failed && value !== "";

  const complete = (prefix: string): void => {
    const n = ++asked.current;
    // Propositions et échec de la saisie précédente retirés : jamais pris pour la nouvelle.
    setCompletion({ prefix, items: [], failed: false });
    setExpanded(false);
    setActive(-1);
    if (prefix === "") return;
    host.complete(prefix).then(
      (entries) => {
        if (n !== asked.current) return;
        const dir = dirOf(prefix);
        setCompletion({
          prefix,
          items: entries.map((e) => ({ path: `${dir}${e.name}${e.isDir ? "/" : ""}`, isDir: e.isDir })),
          failed: false,
        });
        setExpanded(entries.length > 0);
        setActive(-1);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("path completion failed", e);
        setCompletion({ prefix, items: [], failed: true });
        setExpanded(false);
        setActive(-1);
      },
    );
  };

  const edit = (v: string): void => {
    onEdit(v);
    complete(v);
  };

  /** Proposition retenue : un dossier complète la saisie, un fichier s'ouvre. */
  const choose = (s: Suggestion): void => {
    if (s.isDir) edit(s.path);
    else onOpenFile(s.path);
  };

  const shown = expanded && suggestions.length > 0;

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>): void => {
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
        const s = shown ? suggestions[active] : undefined;
        if (s !== undefined) choose(s);
        else onSubmit(value);
        return;
      }
      case "Escape":
        if (!shown) return;
        // Liste repliée ; la fenêtre reste ouverte.
        e.preventDefault();
        e.stopPropagation();
        setExpanded(false);
        setActive(-1);
        return;
      default:
    }
  };

  const listId = `${id}-list`;
  const optionId = (i: number): string => `${id}-opt-${i}`;

  return (
    <div className="fb-path">
      <label className="fb-path-label" htmlFor={`${id}-path`}>
        {t("open-path-label")}
      </label>
      <div className="fb-combo">
        <Tooltip content={t("open-path-tip")}>
          <input
            ref={inputRef}
            id={`${id}-path`}
            type="text"
            role="combobox"
            className="fb-path-input mono"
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
            onKeyDown={onKeyDown}
          />
        </Tooltip>
        <ul
          id={listId}
          role="listbox"
          aria-label={t("open-dlg-suggestions")}
          className="fb-suggestions"
          data-testid="open-suggestions"
          hidden={!shown}
        >
          {suggestions.map((s, i) => (
            <li
              key={s.path}
              id={optionId(i)}
              role="option"
              aria-selected={i === active}
              className={s.isDir ? "fb-suggestion mono is-dir" : "fb-suggestion mono"}
              // Le focus reste dans le champ (`aria-activedescendant`).
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(s)}
            >
              {s.path}
            </li>
          ))}
        </ul>
      </div>
      {failed && (
        <span className="fb-path-failed" role="status" data-testid="open-completion-failed">
          {t("open-dlg-completion-failed")}
        </span>
      )}
    </div>
  );
}
