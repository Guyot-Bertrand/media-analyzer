// Arbre d'une moitié de la vue Syntaxe (SyntaxView.dc.html) : en-tête du volet (repliable), lignes virtualisées
// (`windowFor`) d'un `treegrid` à un seul arrêt de tabulation (`aria-activedescendant`), ligne
// active décrite au clavier. Le rendu d'une ligne (textes, infobulle) vient de la vue.
import { useViewport } from "../../hooks/useViewport";
import { useCallback, useEffect, useId, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { scrollTopFor, windowFor } from "../ReportTable/pages";
import { Tooltip } from "../Tooltip/Tooltip";
import type { PaneId, SyntaxRow } from "./rows";

/** Hauteur d'une ligne (px), celle de la maquette. */
const ROW_H = 21;

/** Textes d'une ligne. */
export interface RowView {
  label: string;
  /** Nom normatif (jamais traduit) : police à chasse fixe, `translate="no"`. */
  normative: boolean;
  value: string;
  len: string;
  off: string;
  interp: string;
  tip: string;
  led: LedState | null;
  /** Gravité de la faute de la ligne (couleur). */
  severity: "error" | "warning" | "info" | null;
  /** Feuille non détaillée (arbre borné) : italique. */
  capped: boolean;
}

export function SyntaxPane({
  pane,
  title,
  sub,
  subRaw = false,
  pres,
  notes,
  rows,
  view,
  activeKey,
  selectedKey,
  matches,
  busy,
  folded = null,
  onFold,
  onActivate,
  onToggle,
  onMessage,
}: {
  pane: PaneId;
  title: string;
  sub: string;
  /** Sous-titre fait de noms normatifs (ensembles de paramètres) : non traduisible. */
  subRaw?: boolean;
  /** Image dont le volet montre l'AU (rang de présentation, `data-pres` du sous-titre). */
  pres?: number;
  /** Mentions sous l'arbre (unités non détaillées, image endommagée…). */
  notes: ReactNode;
  rows: readonly SyntaxRow[];
  view: (row: SyntaxRow) => RowView;
  activeKey: string | null;
  selectedKey: string | null;
  matches: ReadonlySet<string>;
  busy: boolean;
  /** Section repliable : repliée ou non ; `null` : toujours ouverte. */
  folded?: boolean | null;
  onFold?: () => void;
  /** Ligne rendue active (clic ou clavier) : elle devient l'élément sélectionné. */
  onActivate: (row: SyntaxRow) => void;
  onToggle: (row: SyntaxRow, open: boolean) => void;
  /** Mène au message du rapport d'une ligne en faute (Ctrl+Entrée, bouton de la ligne). */
  onMessage: (row: SyntaxRow) => void;
}): JSX.Element {
  const t = useT();
  const baseId = useId();
  const treeRef = useRef<HTMLDivElement | null>(null);
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const attach = useCallback((el: HTMLDivElement | null) => {
    treeRef.current = el;
    setScroller(el);
  }, []);
  const [scrollTop, setScrollTop] = useState(0);
  const viewport = useViewport(scroller);
  const count = rows.length;
  const win = windowFor(count, ROW_H, scrollTop, viewport);
  const at = activeKey === null ? -1 : rows.findIndex((r) => r.key === activeKey);
  const active = at >= 0 ? at : count > 0 ? 0 : -1;
  const activeRow = rows[active];
  const domId = (i: number): string => `${baseId}-r${i}`;

  // Ligne active gardée en vue (clavier, recherche, octet cliqué).
  useEffect(() => {
    const el = treeRef.current;
    if (el === null || active < 0) return;
    const raw = scrollTopFor(active, count, ROW_H, el.scrollTop, viewport);
    const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
    if (el.scrollTop !== st) el.scrollTop = st;
    setScrollTop(st);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- seulement quand la ligne active change
  }, [activeKey, active, viewport, scroller]);

  const go = (i: number): void => {
    const row = rows[Math.max(0, Math.min(count - 1, i))];
    if (row !== undefined) onActivate(row);
  };
  const page = Math.max(1, Math.floor(viewport / ROW_H) - 1);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    const row = rows[active];
    if (row === undefined) return;
    if (e.key === "Enter" && e.ctrlKey) {
      e.preventDefault();
      if (hasMessage(row)) onMessage(row);
      return;
    }
    switch (e.key) {
      case "ArrowDown":
        go(active + 1);
        break;
      case "ArrowUp":
        go(active - 1);
        break;
      case "PageDown":
        go(active + page);
        break;
      case "PageUp":
        go(active - page);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go(count - 1);
        break;
      case "ArrowRight":
        if (row.hasChildren && !row.expanded) onToggle(row, true);
        else if (row.hasChildren) go(active + 1);
        break;
      case "ArrowLeft":
        if (row.hasChildren && row.expanded) onToggle(row, false);
        else if (row.parent !== null) {
          const p = rows.findIndex((r) => r.key === row.parent);
          if (p >= 0) go(p);
        }
        break;
      case "Enter":
      case " ":
        if (row.hasChildren) onToggle(row, !row.expanded);
        else onActivate(row);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  const [focused, setFocused] = useState(false);
  const visible: JSX.Element[] = [];
  for (let i = win.first; i <= win.last; i++) {
    const row = rows[i];
    if (row === undefined) continue;
    const v = view(row);
    const classes = ["sx-row"];
    if (i === active) classes.push("sx-active");
    if (row.key === selectedKey) classes.push("sx-selected");
    if (matches.has(row.key)) classes.push("sx-match");
    if (v.severity !== null) classes.push(`sx-${v.severity}`);
    if (row.node === null) classes.push("sx-unit");
    if (v.capped) classes.push("sx-capped");
    visible.push(
      <Tooltip key={row.key} content={v.tip}>
        <div
          id={domId(i)}
          role="row"
          aria-level={row.depth + 1}
          aria-expanded={row.hasChildren ? row.expanded : undefined}
          aria-selected={row.key === selectedKey}
          aria-describedby={i === active ? `${baseId}-desc` : undefined}
          className={classes.join(" ")}
          style={{ top: win.top + (i - win.first) * ROW_H }}
          data-testid="syntax-row"
          data-key={row.key}
          data-name={row.node === null ? undefined : v.label}
          data-match={matches.has(row.key) || undefined}
          data-severity={v.severity ?? undefined}
          data-capped={v.capped || undefined}
          onClick={() => {
            treeRef.current?.focus({ preventScroll: true });
            onActivate(row);
          }}
          onDoubleClick={() => {
            if (row.hasChildren) onToggle(row, !row.expanded);
          }}
        >
          <span role="gridcell" className="sx-c-el" style={{ paddingLeft: row.depth * 14 }}>
            <span className="sx-caret" aria-hidden="true">
              {row.hasChildren && (
                <svg
                  width="9"
                  height="9"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2.6"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  onClick={(e) => {
                    e.stopPropagation();
                    onToggle(row, !row.expanded);
                  }}
                >
                  <path d={row.expanded ? "M6 9l6 6 6-6" : "M9 6l6 6-6 6"} />
                </svg>
              )}
            </span>
            <span className={v.normative ? "sx-name mono" : "sx-name"} translate={v.normative ? "no" : undefined} lang={v.normative ? "en" : undefined} data-testid="syntax-el">
              {v.label}
            </span>
          </span>
          <span role="gridcell" className="sx-c-val mono" data-testid="syntax-val">
            {v.value}
          </span>
          <span role="gridcell" className="sx-c-len mono" data-testid="syntax-len">
            {v.len}
          </span>
          <span role="gridcell" className="sx-c-off mono" data-testid="syntax-off">
            {v.off}
          </span>
          <span role="gridcell" className="sx-c-int" data-testid="syntax-int">
            {v.led !== null && <Led state={v.led} size={11} label={t(LED_LABEL_IDS[v.led])} />}
            <span className="sx-int-text">{v.interp}</span>
            {hasMessage(row) && (
              <Tooltip content={t("syntax-message-tip")} shortcut="Ctrl+Enter">
                <button
                  type="button"
                  className="sx-message"
                  data-testid="syntax-message"
                  aria-label={t("syntax-message-tip")}
                  tabIndex={-1}
                  onClick={(e) => {
                    e.stopPropagation();
                    onActivate(row);
                    onMessage(row);
                  }}
                >
                  <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" aria-hidden="true">
                    <path d="M4 5h16v11H9l-5 4z" />
                  </svg>
                </button>
              </Tooltip>
            )}
          </span>
        </div>
      </Tooltip>,
    );
  }

  return (
    <section className={`sx-pane sx-pane-${pane}${count > 3 ? " sx-pane-many" : ""}`} aria-label={title} data-testid={`syntax-pane-${pane}`}>
      <div className="sx-pane-head">
        {folded === null ? (
          <span className="sx-pane-title">{title}</span>
        ) : (
          <Tooltip content={t(folded ? "syntax-params-unfold-tip" : "syntax-params-fold-tip")}>
            <button type="button" className="sx-fold" data-testid={`syntax-${pane}-fold`} aria-expanded={!folded} onClick={onFold}>
              <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d={folded ? "M9 6l6 6-6 6" : "M6 9l6 6 6-6"} />
              </svg>
              <span className="sx-pane-title">{title}</span>
            </button>
          </Tooltip>
        )}
        <span className="sx-pane-sub" data-testid={`syntax-sub-${pane}`} data-pres={pres} translate={subRaw ? "no" : undefined}>
          {sub}
        </span>
      </div>
      {folded !== true && (
        <>
          <Tooltip content={t("syntax-tree-tip")} hover={false}>
            <div
              ref={attach}
              role="treegrid"
              aria-label={title}
              aria-activedescendant={active >= 0 ? domId(active) : undefined}
              aria-busy={busy || undefined}
              tabIndex={0}
              className="sx-scroller"
              data-testid={`syntax-tree-${pane}`}
              onKeyDown={onKeyDown}
              onFocus={() => setFocused(true)}
              onBlur={() => setFocused(false)}
              onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
            >
              <div role="rowgroup" className="sx-sizer" style={{ height: win.height }}>
                {visible}
              </div>
            </div>
          </Tooltip>
          <div id={`${baseId}-desc`} className="sx-desc" data-testid={`syntax-active-desc-${pane}`} hidden={!focused}>
            {activeRow === undefined ? "" : describe(view(activeRow))}
          </div>
          {notes}
        </>
      )}
    </section>
  );
}

/** En-têtes des colonnes des deux arbres. */
export function SyntaxColumns(): JSX.Element {
  const t = useT();
  return (
    <div className="sx-cols" aria-hidden="true">
      <Tooltip content={t("syntax-col-el-tip")}>
        <span className="sx-c-el">{t("syntax-col-el")}</span>
      </Tooltip>
      <Tooltip content={t("syntax-col-val-tip")}>
        <span className="sx-c-val">{t("syntax-col-val")}</span>
      </Tooltip>
      <Tooltip content={t("syntax-col-len-tip")}>
        <span className="sx-c-len">{t("syntax-col-len")}</span>
      </Tooltip>
      <Tooltip content={t("syntax-col-off-tip")}>
        <span className="sx-c-off">{t("syntax-col-off")}</span>
      </Tooltip>
      <Tooltip content={t("syntax-col-int-tip")}>
        <span className="sx-c-int">{t("syntax-col-int")}</span>
      </Tooltip>
    </div>
  );
}

/** Ligne d'un élément en faute (l'en-tête d'une unité n'a pas de message à lui). */
function hasMessage(row: SyntaxRow): boolean {
  return row.node !== null && (row.unit.tree.nodes[row.node]?.fault ?? null) !== null;
}

/** Description de la ligne active (lecteur d'écran, focus clavier) : colonnes puis infobulle. */
function describe(v: RowView): string {
  return [v.label, v.value, v.len, v.off, v.interp, v.tip].filter((x) => x !== "").join(" · ");
}
