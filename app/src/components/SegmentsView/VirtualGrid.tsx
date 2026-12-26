// Grille virtualisée des listes longues de l'onglet Segments (table des segments, événements) :
// seules les lignes visibles sont rendues, posées à leur rang dans un contenu à la hauteur de la
// liste. Focus unique sur la grille (`aria-activedescendant`), lignes sans élément interactif ;
// clavier : ↑ ↓, Page préc./suiv., Début, Fin pour la ligne active, Entrée pour l'ouvrir. Un clic
// rend la ligne active et le focus à la grille ; un double-clic l'ouvre.
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { useViewport } from "../../hooks/useViewport";
import { useRootData } from "../../theme";
import { rowTouches, scrollTopFor, windowFor } from "../ReportTable/pages";
import { Tooltip } from "../Tooltip/Tooltip";

/** Hauteur d'une ligne sans `--row-h` lisible (jsdom). */
const ROW_H = 22;

function rowHeightOf(el: HTMLElement | null): number {
  if (el === null) return ROW_H;
  const v = parseFloat(getComputedStyle(el).getPropertyValue("--row-h"));
  return Number.isFinite(v) && v > 0 ? v : ROW_H;
}

/** Défilement d'une grille, propre à son propriétaire (session et liste). */
export interface GridScroll {
  attach: (el: HTMLDivElement | null) => void;
  top: number;
  setTop: (top: number) => void;
  viewport: number;
  rowH: number;
  /** Rangs visibles (le dernier peut dépasser la liste). */
  first: number;
  last: number;
}

export function useGridScroll(owner: string | null): GridScroll {
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const [scroll, setScroll] = useState<{ owner: string | null; top: number }>({ owner, top: 0 });
  const viewport = useViewport(scroller);
  const density = useRootData("density");
  const rowH = useMemo(() => {
    void density;
    return rowHeightOf(scroller);
  }, [scroller, density]);
  const top = scroll.owner === owner ? scroll.top : 0;
  const first = Math.floor(top / rowH);
  return {
    attach: setScroller,
    top,
    setTop: (t) => setScroll({ owner, top: t }),
    viewport,
    rowH,
    first,
    last: first + Math.ceil(viewport / rowH),
  };
}

export interface GridColumn {
  key: string;
  label: string;
  tip: string;
  className?: string;
}

/** Ligne rendue : ses cellules (dans l'ordre des colonnes), son infobulle, ses attributs de test. */
export interface GridRow {
  cells: ReactNode[];
  tip: string;
  className?: string | undefined;
  data?: Record<string, string | number | undefined>;
}

export function VirtualGrid({
  scroll,
  count,
  label,
  tip,
  columns,
  template,
  testid,
  active,
  onActive,
  onOpen,
  renderRow,
  empty,
  reveal = null,
  onRevealed,
}: {
  scroll: GridScroll;
  count: number;
  label: string;
  /** Infobulle de la grille (navigation au clavier). */
  tip: string;
  columns: GridColumn[];
  /** Largeurs des colonnes (`grid-template-columns`). */
  template: string;
  testid: string;
  active: number | null;
  onActive: (i: number) => void;
  onOpen: (i: number) => void;
  /** Ligne `i` ; `null` tant que sa page n'est pas lue. */
  renderRow: (i: number) => GridRow | null;
  /** Texte d'une liste vide. */
  empty: string;
  /**
   * Ligne demandée par une autre vue (losange de la barre de position, panneau Données) : rendue
   * active et ramenée dans la vue, sans prendre le focus ; `onRevealed` dit qu'elle est servie.
   */
  reveal?: { row: number; nonce: number } | null;
  onRevealed?: () => void;
}): JSX.Element {
  const baseId = useId();
  const rowId = (i: number): string => `${baseId}-row-${i}`;
  const { rowH, viewport, attach, setTop } = scroll;
  const scroller = useRef<HTMLDivElement | null>(null);
  const win = windowFor(count, rowH, scroll.top, viewport);

  /** Ligne `i` active et ramenée dans la vue. */
  const focusRow = (i: number): void => {
    if (count === 0) return;
    const to = Math.min(Math.max(0, i), count - 1);
    onActive(to);
    bringIntoView(to);
  };

  const bringIntoView = (to: number): void => {
    const el = scroller.current;
    if (el === null) return;
    const raw = scrollTopFor(to, count, rowH, el.scrollTop, viewport);
    const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
    if (el.scrollTop !== st) el.scrollTop = st;
    setTop(st);
  };

  // Zone rétrécie (détail ouvert, panneau agrandi) : la ligne active qui était visible, même
  // coupée par un bord, revient en entier ; une ligne quittée au défilement ne ramène pas la vue.
  const measured = useRef(viewport);
  useLayoutEffect(() => {
    const before = measured.current;
    measured.current = viewport;
    const el = scroller.current;
    if (viewport >= before || viewport === 0 || active === null || active >= count || el === null) return;
    if (!rowTouches(active, count, rowH, el.scrollTop, before)) return;
    bringIntoView(active);
  });

  const served = useRef<number | null>(null);
  const revealRef = useRef({ focusRow, onRevealed });
  useEffect(() => {
    revealRef.current = { focusRow, onRevealed };
  });
  const revealRow = reveal?.row ?? null;
  const revealNonce = reveal?.nonce ?? null;
  // Servie une fois la hauteur visible mesurée : avant, la ligne serait ramenée hors de la vue.
  useEffect(() => {
    if (revealRow === null || revealNonce === null || served.current === revealNonce || count === 0 || viewport === 0) return;
    served.current = revealNonce;
    revealRef.current.focusRow(revealRow);
    revealRef.current.onRevealed?.();
  }, [revealRow, revealNonce, count, viewport]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (count === 0) return;
    const page = Math.max(1, Math.floor(viewport / rowH));
    const at = active ?? -1;
    switch (e.key) {
      case "ArrowDown":
        focusRow(at + 1);
        break;
      case "ArrowUp":
        focusRow(at <= 0 ? 0 : at - 1);
        break;
      case "PageDown":
        focusRow(at + page);
        break;
      case "PageUp":
        focusRow(at - page);
        break;
      case "Home":
        focusRow(0);
        break;
      case "End":
        focusRow(count - 1);
        break;
      case "Enter":
        if (active === null) return;
        onOpen(active);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  const cols = { "--sg-cols": template } as CSSProperties;
  const visible: JSX.Element[] = [];
  for (let i = win.first; i <= win.last; i++) {
    const r = renderRow(i);
    const top = win.top + (i - win.first) * rowH;
    const classes = ["sg-row"];
    if (i === active) classes.push("sg-active");
    if (r?.className !== undefined) classes.push(r.className);
    const data: Record<string, string | number | undefined> = {};
    for (const [k, v] of Object.entries(r?.data ?? {})) data[`data-${k}`] = v;
    const row = (
      <div
        key={i}
        id={rowId(i)}
        role="row"
        aria-rowindex={i + 2}
        aria-selected={i === active}
        aria-busy={r === null ? true : undefined}
        className={classes.join(" ")}
        style={{ top }}
        data-testid={`${testid}-row`}
        data-index={i}
        {...data}
        onClick={(e) => {
          onActive(i);
          e.currentTarget.closest<HTMLElement>('[role="grid"]')?.focus();
        }}
        onDoubleClick={() => {
          onActive(i);
          onOpen(i);
        }}
      >
        {r === null
          ? columns.map((c) => <span key={c.key} role="gridcell" className={c.className} />)
          : r.cells.map((cell, k) => (
              <span key={columns[k]?.key ?? k} role="gridcell" className={columns[k]?.className}>
                {cell}
              </span>
            ))}
      </div>
    );
    visible.push(
      r === null ? (
        row
      ) : (
        <Tooltip key={i} content={r.tip}>
          {row}
        </Tooltip>
      ),
    );
  }

  return (
    <Tooltip content={tip} hover={false}>
      <div
        role="grid"
        tabIndex={0}
        aria-label={label}
        aria-rowcount={count + 1}
        aria-activedescendant={active !== null && active >= win.first && active <= win.last ? rowId(active) : undefined}
        className="sg-grid"
        style={cols}
        data-testid={testid}
        onKeyDown={onKeyDown}
      >
        <div role="rowgroup" className="sg-colheads">
          <div role="row" aria-rowindex={1} className="sg-colhead-row">
            {columns.map((c) => (
              <Tooltip key={c.key} content={c.tip}>
                <span role="columnheader" className={c.className}>
                  {c.label}
                </span>
              </Tooltip>
            ))}
          </div>
        </div>
        <div
          ref={(el) => {
            scroller.current = el;
            attach(el);
          }}
          className="sg-scroller"
          data-testid={`${testid}-scroller`}
          onScroll={(e) => setTop(e.currentTarget.scrollTop)}
        >
          <div role="rowgroup" className="sg-sizer" style={{ height: win.height }}>
            {visible}
          </div>
        </div>
        {count === 0 && <span className="sg-none">{empty}</span>}
      </div>
    </Tooltip>
  );
}
