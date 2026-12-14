// Dossier de travail des réglages (SET.LOG.01) : saisie d'un chemin, dossiers proposés par l'hôte
// (`Host.complete`, flèches, Entrée retient le dossier proposé sans valider le dialogue).
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useHost } from "../../store/context";
import { dirOf } from "../ExportDialog/ExportDialog";
import { Tooltip } from "../Tooltip/Tooltip";

/** Dossier de travail : saisie d'un chemin, dossiers proposés par l'hôte (`Host.complete`). */
export function WorkDirField({ value, onChange }: { value: string; onChange: (v: string) => void }): JSX.Element {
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
        const dirs = entries.filter((e) => e.isDir).map((e) => `${dir}${e.name}/`);
        setSuggestions(dirs);
        setExpanded(dirs.length > 0);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("work dir completion failed", e);
        setFailed(true);
      },
    );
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
      if (s !== undefined) edit(s);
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
      <Tooltip content={t("set-work-dir-tip")}>
        <input
          type="text"
          role="combobox"
          className="set-input set-path-input mono"
          aria-label={t("set-work-dir")}
          aria-autocomplete="list"
          aria-expanded={shown}
          aria-controls={listId}
          aria-activedescendant={shown && active >= 0 ? `${id}-opt-${active}` : undefined}
          placeholder={t("set-work-dir-placeholder")}
          spellCheck={false}
          autoComplete="off"
          value={value}
          onChange={(e) => edit(e.currentTarget.value)}
          onKeyDown={onKey}
        />
      </Tooltip>
      <ul id={listId} role="listbox" aria-label={t("set-work-dir-suggestions")} className="set-path-list" hidden={!shown}>
        {suggestions.map((s, i) => (
          <li
            key={s}
            id={`${id}-opt-${i}`}
            role="option"
            aria-selected={i === active}
            className="set-path-option mono"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => edit(s)}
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
