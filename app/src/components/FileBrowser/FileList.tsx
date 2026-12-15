// Liste de la fenêtre d'ouverture : grille (`role="grid"`) à un seul arrêt de tabulation
// (`aria-activedescendant`), en-têtes Nom / Taille / Date cliquables (`aria-sort`). Clavier :
// ↑ ↓ Début Fin PgPréc PgSuiv, Entrée (double-clic de même), Retour arrière (dossier parent),
// lettres : saut à la 1re entrée dont le nom commence par la saisie (tampon remis à zéro après
// 1 s). La ligne active est défilée en vue. Les touches pressées sur un bouton d'en-tête restent
// à ce bouton. Lignes mémoïsées : une flèche ne rend de nouveau que les deux lignes concernées.
import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  type FocusEvent,
  type JSX,
  type KeyboardEvent,
} from "react";
import type { DirEntry } from "../../api/types";
import { formatBytes, formatDate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { Icon } from "../TitleBar/icons";
import { Tooltip } from "../Tooltip/Tooltip";
import { typeAhead, type Sort, type SortKey } from "./model";

/** Tampon de la saisie au clavier remis à zéro après ce délai sans touche (ms). */
export const TYPE_AHEAD_RESET_MS = 1000;
/** Hauteur d'une ligne (px, FileBrowser.css) : pas de PgPréc / PgSuiv. */
const ROW_H = 22;
/** Pas de PgPréc / PgSuiv quand la hauteur de la liste est inconnue. */
const DEFAULT_PAGE = 10;

const COLUMNS: readonly SortKey[] = ["name", "size", "date"];

/** Ligne de la liste ; rendue de nouveau seulement si ses propriétés changent. */
const Row = memo(function Row({
  entry,
  id,
  rowIndex,
  selected,
  lang,
  onPick,
  onOpen,
}: {
  entry: DirEntry;
  id: string;
  rowIndex: number;
  selected: boolean;
  lang: "fr" | "en";
  onPick: (name: string) => void;
  onOpen: (entry: DirEntry) => void;
}): JSX.Element {
  return (
    <div
      id={id}
      role="row"
      aria-rowindex={rowIndex}
      aria-selected={selected}
      className={entry.isDir ? "fb-row fb-entry is-dir" : "fb-row fb-entry"}
      data-testid="open-entry"
      data-name={entry.name}
      onClick={() => onPick(entry.name)}
      onDoubleClick={() => onOpen(entry)}
    >
      <div role="gridcell" className="fb-col-name">
        <span className="fb-icon" aria-hidden="true">
          <Icon name={entry.isDir ? "open" : "file"} size={14} />
        </span>
        <span className="fb-name mono">{entry.name}</span>
      </div>
      <div role="gridcell" className="fb-col-size mono">
        {entry.isDir ? "" : entry.size === null ? "—" : formatBytes(entry.size, lang)}
      </div>
      <div role="gridcell" className="fb-col-date">
        {entry.modifiedMs === null ? "—" : formatDate(entry.modifiedMs, lang)}
      </div>
    </div>
  );
});

export function FileList({
  rows,
  label,
  sort,
  onSort,
  active,
  onActive,
  onActivate,
  onUp,
  onEngage,
  busy,
}: {
  rows: readonly DirEntry[];
  label: string;
  sort: Sort;
  onSort: (key: SortKey) => void;
  /** Nom de l'entrée active ; `null` ou absent de la liste : la 1re. */
  active: string | null;
  onActive: (name: string) => void;
  /** Entrée, double-clic : ouvrir un fichier ou entrer dans un dossier. */
  onActivate: (entry: DirEntry) => void;
  /** Retour arrière. */
  onUp: () => void;
  /** La liste prend la main (focus, clic sur une ligne) : le bouton « Ouvrir » vaut pour elle. */
  onEngage: () => void;
  busy: boolean;
}): JSX.Element {
  const t = useT();
  const lang = useLocale() === "en" ? "en" : "fr";
  const id = useId();
  const grid = useRef<HTMLDivElement>(null);
  const buffer = useRef("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => () => clearTimeout(timer.current), []);

  // Gestionnaires stables des lignes (mémoïsées) : ils lisent les dernières propriétés.
  const latest = useRef({ onActive, onActivate, onEngage });
  useLayoutEffect(() => {
    latest.current = { onActive, onActivate, onEngage };
  });
  const pick = useCallback((name: string) => {
    latest.current.onEngage();
    latest.current.onActive(name);
    grid.current?.focus();
  }, []);
  const open = useCallback((entry: DirEntry) => latest.current.onActivate(entry), []);

  const found = active === null ? -1 : rows.findIndex((r) => r.name === active);
  const index = rows.length === 0 ? -1 : Math.max(0, found);
  const rowId = (i: number): string => `${id}-row-${i}`;

  const activeId = index >= 0 ? rowId(index) : undefined;

  // Ligne active défilée en vue.
  useEffect(() => {
    if (activeId !== undefined) document.getElementById(activeId)?.scrollIntoView?.({ block: "nearest" });
  }, [activeId, rows]);

  const moveTo = (i: number): void => {
    const r = rows[Math.max(0, Math.min(i, rows.length - 1))];
    if (r !== undefined) onActive(r.name);
  };

  const page = (): number => {
    const h = grid.current?.clientHeight ?? 0;
    return h > 0 ? Math.max(1, Math.floor(h / ROW_H) - 2) : DEFAULT_PAGE;
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    // Touche d'un bouton d'en-tête (Entrée, Espace : trier) : pas une touche de la liste.
    if (e.target !== e.currentTarget) return;
    const moves: Record<string, () => number> = {
      ArrowDown: () => index + 1,
      ArrowUp: () => index - 1,
      Home: () => 0,
      End: () => rows.length - 1,
      PageDown: () => index + page(),
      PageUp: () => index - page(),
    };
    const move = moves[e.key];
    if (move !== undefined) {
      e.preventDefault();
      moveTo(move());
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      const r = rows[index];
      if (r !== undefined) onActivate(r);
      return;
    }
    if (e.key === "Backspace") {
      e.preventDefault();
      onUp();
      return;
    }
    if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      // Nouvelle saisie : à partir de l'entrée qui suit l'active ; saisie prolongée : de l'active.
      const from = buffer.current === "" ? index + 1 : index;
      buffer.current += e.key;
      const i = typeAhead(rows, buffer.current, Math.max(0, from));
      if (i >= 0) moveTo(i);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        buffer.current = "";
      }, TYPE_AHEAD_RESET_MS);
    }
  };

  const sortOf = (key: SortKey): "ascending" | "descending" | "none" =>
    sort.key !== key ? "none" : sort.descending ? "descending" : "ascending";

  return (
    <Tooltip content={t("open-list-tip")} hover={false}>
      <div
        ref={grid}
        role="grid"
        aria-label={label}
        aria-rowcount={rows.length + 1}
        aria-busy={busy || undefined}
        aria-activedescendant={activeId}
        tabIndex={0}
        className="fb-list"
        data-testid="open-list"
        onKeyDown={onKeyDown}
        onFocus={(e: FocusEvent<HTMLDivElement>) => {
          if (e.target === e.currentTarget) onEngage();
        }}
      >
        <div role="rowgroup" className="fb-head">
          <div role="row" className="fb-row" aria-rowindex={1}>
            {COLUMNS.map((key) => (
              <div key={key} role="columnheader" aria-sort={sortOf(key)} className={`fb-col-${key}`}>
                <Tooltip content={t(`open-col-${key}-tip`)}>
                  <button type="button" className="fb-sort" onClick={() => onSort(key)}>
                    {t(`open-col-${key}`)}
                    <span className="fb-sort-mark" aria-hidden="true">
                      {sortOf(key) === "ascending" ? "▲" : sortOf(key) === "descending" ? "▼" : ""}
                    </span>
                  </button>
                </Tooltip>
              </div>
            ))}
          </div>
        </div>
        <div role="rowgroup">
          {rows.map((r, i) => (
            <Row
              key={r.name}
              entry={r}
              id={rowId(i)}
              rowIndex={i + 2}
              selected={i === index}
              lang={lang}
              onPick={pick}
              onOpen={open}
            />
          ))}
        </div>
      </div>
    </Tooltip>
  );
}
