// Chemin des réglages : dossier de travail (WORK.MAX.01, mode `dir`) ou fichier de CA (NET.TLS.01,
// mode `file`). Saisie d'un chemin, entrées proposées par l'hôte (`Host.complete` : dossiers, et
// fichiers en mode `file`) ; flèches, Entrée retient l'entrée proposée sans valider le dialogue.
// Un dossier retenu relance la complétion, un fichier la clôt. Un échec de complétion est
// journalisé sans le chemin saisi (donnée personnelle).
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useHost } from "../../store/context";
import { dirOf } from "../ExportDialog/ExportDialog";
import { Tooltip } from "../Tooltip/Tooltip";

/** Libellés d'un champ de chemin (clés de traduction). */
export interface PathFieldText {
  label: string;
  tip: string;
  placeholder: string;
  suggestions: string;
}

const WORK_DIR_TEXT: PathFieldText = {
  label: "set-work-dir",
  tip: "set-work-dir-tip",
  placeholder: "set-work-dir-placeholder",
  suggestions: "set-work-dir-suggestions",
};

/** Champ de chemin : saisie, dossiers (et fichiers en mode `file`) proposés par l'hôte. */
export function WorkDirField({
  value,
  onChange,
  mode = "dir",
  text = WORK_DIR_TEXT,
  testId,
}: {
  value: string;
  onChange: (v: string) => void;
  mode?: "dir" | "file";
  text?: PathFieldText;
  testId?: string;
}): JSX.Element {
  const t = useT();
  const host = useHost();
  const id = useId();
  const [suggestions, setSuggestions] = useState<string[]>([]);
  const [expanded, setExpanded] = useState(false);
  const [active, setActive] = useState(-1);
  const [failed, setFailed] = useState(false);
  /** Numéro de la dernière saisie : une complétion antérieure est périmée. */
  const asked = useRef(0);
  useEffect(
    () => () => {
      asked.current += 1;
    },
    [],
  );
  const edit = (v: string): void => {
    onChange(v);
    const n = ++asked.current;
    setSuggestions([]);
    setExpanded(false);
    setActive(-1);
    setFailed(false);
    if (v.trim() === "") return;
    host.complete(v).then(
      (entries) => {
        if (n !== asked.current) return;
        const dir = dirOf(v);
        const found = entries.filter((e) => e.isDir || mode === "file").map((e) => (e.isDir ? `${dir}${e.name}/` : `${dir}${e.name}`));
        setSuggestions(found);
        setExpanded(found.length > 0);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("path completion failed", e instanceof Error ? e.name : typeof e);
        setFailed(true);
      },
    );
  };
  /** Entrée proposée retenue : un dossier relance la complétion, un fichier la clôt. */
  const pick = (s: string): void => {
    if (s.endsWith("/")) {
      edit(s);
      return;
    }
    asked.current += 1;
    onChange(s);
    setSuggestions([]);
    setExpanded(false);
    setActive(-1);
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>): void => {
    const n = suggestions.length;
    if (e.key === "ArrowDown" && n > 0) {
      e.preventDefault();
      setExpanded(true);
      setActive((a) => (a + 1) % n);
    } else if (e.key === "ArrowUp" && n > 0) {
      e.preventDefault();
      setExpanded(true);
      setActive((a) => (a <= 0 ? n - 1 : a - 1));
    } else if (e.key === "Enter" && expanded && active >= 0) {
      // Dossier proposé retenu ; Entrée ne valide pas le dialogue.
      e.preventDefault();
      e.stopPropagation();
      const s = suggestions[active];
      if (s !== undefined) pick(s);
    } else if (e.key === "Escape" && expanded) {
      e.preventDefault();
      e.stopPropagation();
      setExpanded(false);
      setActive(-1);
    }
  };
  const shown = expanded && suggestions.length > 0;
  const listId = `${id}-list`;
  return (
    <div className="set-path">
      <Tooltip content={t(text.tip)}>
        <input
          type="text"
          role="combobox"
          className="set-input set-path-input mono"
          aria-label={t(text.label)}
          aria-autocomplete="list"
          aria-expanded={shown}
          aria-controls={listId}
          aria-activedescendant={shown && active >= 0 ? `${id}-opt-${active}` : undefined}
          placeholder={t(text.placeholder)}
          data-testid={testId}
          spellCheck={false}
          autoComplete="off"
          value={value}
          onChange={(e) => edit(e.currentTarget.value)}
          onKeyDown={onKey}
        />
      </Tooltip>
      <ul id={listId} role="listbox" aria-label={t(text.suggestions)} className="set-path-list" hidden={!shown}>
        {suggestions.map((s, i) => (
          <li
            key={s}
            id={`${id}-opt-${i}`}
            role="option"
            aria-selected={i === active}
            className="set-path-option mono"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => pick(s)}
          >
            {s}
          </li>
        ))}
      </ul>
      {failed && (
        <span className="set-path-failed" role="status">
          {t("set-completion-failed")}
        </span>
      )}
    </div>
  );
}
