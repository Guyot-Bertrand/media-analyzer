// Table d'entrées d'une boîte (mode Table du détail, BoxTree.dc.html) : pages de 200 entrées lues
// par `box_detail` (`from`, `count`), lignes virtualisées (`windowFor`), « Aller à l'entrée »,
// ligne active au clavier (↑ ↓ Début Fin ; Page préc. / suiv. et Entrée par les raccourcis de la vue),
// colonne Image quand une ligne mène à son image (`stsz`, `stss`, `trun`). Les entrées ne sont jamais
// des nœuds de l'arbre (Q4).
import type { BoxEntriesView, ParamValue } from "@contract";
import { useCallback, useLayoutEffect, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { useViewport } from "../../hooks/useViewport";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { scrollTopFor, windowFor } from "../ReportTable/pages";
import { Tooltip } from "../Tooltip/Tooltip";
import { formatParam } from "./boxes";

/** Entrées par page. */
export const TABLE_PAGE = 200;
/** Hauteur d'une ligne (px). */
const ROW_H = 20;

export interface TableApi {
  page: (dir: 1 | -1) => void;
  open: () => void;
}

export function PagedTable({
  label,
  entries,
  loading,
  onPage,
  imageOf,
  onImage,
  apiRef,
}: {
  /** Nom de la table (type de la boîte). */
  label: string;
  entries: BoxEntriesView;
  loading: boolean;
  /** Lit la page qui commence à l'entrée `from`. */
  onPage: (from: number) => void;
  /** Image (ordre de décodage) d'une entrée, `null` sans lien. */
  imageOf: ((index: number, row: readonly ParamValue[]) => number | null) | null;
  onImage: (decodeIdx: number) => void;
  apiRef: { current: TableApi | null };
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const { total, from, rows, columns } = entries;
  const pages = Math.max(1, Math.ceil(total / TABLE_PAGE));
  const pageIdx = Math.floor(from / TABLE_PAGE);

  // Entrée active (rang dans toute la table) ; -1 : aucune.
  const [active, setActive] = useState(-1);
  // Entrée demandée par « Aller à l'entrée » : amenée en vue quand sa page est là.
  const pending = useRef<number | null>(null);
  const [jump, setJump] = useState("");

  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const attach = useCallback((el: HTMLDivElement | null) => {
    scrollerRef.current = el;
    setScroller(el);
  }, []);
  const viewport = useViewport(scroller);
  // Défilement propre à la page : une autre page repart du haut.
  const [scroll, setScroll] = useState<{ owner: number; top: number }>({ owner: 0, top: 0 });
  const scrollTop = scroll.owner === from ? scroll.top : 0;
  const win = windowFor(rows.length, ROW_H, scrollTop, viewport);
  const show = useCallback(
    (i: number) => {
      const el = scrollerRef.current;
      if (el === null) return;
      const raw = scrollTopFor(i, rows.length, ROW_H, el.scrollTop, viewport);
      const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
      if (el.scrollTop !== st) el.scrollTop = st;
      setScroll({ owner: from, top: st });
    },
    [rows.length, viewport, from],
  );
  // Nouvelle page : en haut, ou sur l'entrée demandée.
  useLayoutEffect(() => {
    const el = scrollerRef.current;
    if (el !== null) el.scrollTop = 0;
  }, [from]);
  useLayoutEffect(() => {
    const p = pending.current;
    if (p === null || p < from || p >= from + rows.length) return;
    pending.current = null;
    show(p - from);
  });

  const goPage = useCallback(
    (p: number) => {
      const q = Math.max(0, Math.min(pages - 1, p));
      if (q !== pageIdx) onPage(q * TABLE_PAGE);
    },
    [pages, pageIdx, onPage],
  );
  const imageAt = (abs: number): number | null => {
    const r = rows[abs - from];
    return imageOf === null || r === undefined ? null : imageOf(abs, r);
  };
  useLayoutEffect(() => {
    apiRef.current = {
      page: (dir) => goPage(pageIdx + dir),
      open: () => {
        const img = active >= from && active < from + rows.length ? imageAt(active) : null;
        if (img !== null) onImage(img);
      },
    };
  });

  const onKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (rows.length === 0) return;
    const cur = active >= from && active < from + rows.length ? active - from : -1;
    let to: number;
    switch (e.key) {
      case "ArrowDown":
        to = Math.min(rows.length - 1, cur + 1);
        break;
      case "ArrowUp":
        to = Math.max(0, cur - 1);
        break;
      case "Home":
        to = 0;
        break;
      case "End":
        to = rows.length - 1;
        break;
      default:
        return;
    }
    e.preventDefault();
    setActive(from + to);
    show(to);
  };

  const runJump = (): void => {
    const n = Number.parseInt(jump.replace(/[\s\u00a0\u202f]/g, ""), 10);
    if (!Number.isFinite(n) || n < 1 || n > total) return;
    const abs = n - 1;
    pending.current = abs;
    setActive(abs);
    const p = Math.floor(abs / TABLE_PAGE);
    if (p !== pageIdx) onPage(p * TABLE_PAGE);
  };

  const last = from + rows.length;
  const visible: JSX.Element[] = [];
  for (let i = win.first; i <= win.last; i++) {
    const r = rows[i];
    if (r === undefined) continue;
    const abs = from + i;
    const img = imageOf === null ? null : imageOf(abs, r);
    visible.push(
      <div
        key={abs}
        role="row"
        aria-selected={abs === active}
        aria-rowindex={abs + 2}
        className={abs === active ? "bx-entry bx-entry--active" : "bx-entry"}
        style={{ top: win.top + (i - win.first) * ROW_H }}
        data-testid="box-entry"
        onClick={() => setActive(abs)}
      >
        <span role="cell" className="bx-e-n mono">
          {formatInt(abs + 1, l)}
        </span>
        {r.map((v, c) => (
          <span key={c} role="cell" className="bx-e-v mono">
            {formatParam(v, l, upper)}
          </span>
        ))}
        {imageOf !== null && (
          <span role="cell" className="bx-e-img mono">
            {img !== null && (
              <button
                type="button"
                tabIndex={-1}
                className="bx-e-link"
                aria-label={t("box-table-image-tip")}
                title={t("box-table-image-tip")}
                onClick={(e) => {
                  e.stopPropagation();
                  onImage(img);
                }}
              >
                {formatInt(img, l)}
              </button>
            )}
          </span>
        )}
      </div>,
    );
  }

  return (
    <div className="bx-table">
      <div role="toolbar" aria-label={t("box-pager")} className="bx-pager">
        <Tooltip content={t("box-page-prev-tip")} shortcut="PageUp">
          <button type="button" className="bx-icon" aria-label={t("box-page-prev")} disabled={pageIdx === 0} onClick={() => goPage(pageIdx - 1)}>
            ‹
          </button>
        </Tooltip>
        <span className="bx-range mono" data-testid="box-table-range" aria-live="polite">
          {t("box-table-range", { first: formatInt(total === 0 ? 0 : from + 1, l), last: formatInt(last, l), total: formatInt(total, l) })}
        </span>
        <Tooltip content={t("box-page-next-tip")} shortcut="PageDown">
          <button type="button" className="bx-icon" aria-label={t("box-page-next")} disabled={pageIdx >= pages - 1} onClick={() => goPage(pageIdx + 1)}>
            ›
          </button>
        </Tooltip>
        {loading && <span className="bx-loading">{t("box-loading")}</span>}
        <span className="bx-spacer" />
        <label className="bx-jump">
          <span>{t("box-jump")}</span>
          <input
            type="text"
            inputMode="numeric"
            className="mono"
            aria-label={t("box-jump")}
            value={jump}
            onChange={(e) => setJump(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              runJump();
            }}
          />
        </label>
      </div>
      <div role="table" aria-label={label} aria-rowcount={total + 1} className="bx-grid">
        <div role="row" aria-rowindex={1} className="bx-entry bx-entry--head">
          <span role="columnheader" className="bx-e-n">
            {t("box-table-entry")}
          </span>
          {columns.map((c) => (
            <Tooltip key={c} content={t(`box-field-${c.replace(/_/g, "-")}`)}>
              <span role="columnheader" className="bx-e-v mono" translate="no">
                {c}
              </span>
            </Tooltip>
          ))}
          {imageOf !== null && (
            <span role="columnheader" className="bx-e-img">
              {t("box-table-image")}
            </span>
          )}
        </div>
        <div
          ref={attach}
          role="rowgroup"
          tabIndex={0}
          className="bx-table-scroller"
          data-testid="box-table-scroller"
          data-box-table=""
          onKeyDown={onKey}
          onScroll={(e) => setScroll({ owner: from, top: e.currentTarget.scrollTop })}
        >
          <div className="bx-sizer" style={{ height: win.height }}>
            {visible}
          </div>
        </div>
      </div>
    </div>
  );
}

