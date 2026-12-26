// Vue Manifeste d'un MPD (ManifestView.dc.html `source="dash"`, M8cDASH ; UI.DASH.MANIFEST.01) : le
// XML tel que reçu, coloré, numéroté, messages du rapport en marge. Une ligne plus large que la vue
// (MPD sur une seule ligne) est coupée à l'affichage seulement, son numéro sur le premier morceau.
// Éléments repliables d'après le moteur (`fold_end`) : clic sur le chevron, ← et →.
// Sous la ligne que désigne le moteur (`anchor_line`), les segments calculés de la Representation
// choisie dans l'arbre (à défaut, analysée) : lignes synthétiques sans numéro, trame de points et
// « C », lues par pages ; « Afficher les segments calculés » les retire et laisse le MPD exact.
// Un message du rapport mène à son élément, déplié s'il le faut. La copie d'une sélection rend le
// texte reçu : lignes repliées comprises, segments calculés exclus.
import type { DashRepInfo, ManifestText, StructureNode } from "@contract";
import { useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type JSX, type KeyboardEvent } from "react";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { manifestSession } from "../../store/app";
import { useApp, useAppStore } from "../../store/context";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { filterReportByLine } from "../ReportTable/reveal";
import { windowFor } from "../ReportTable/pages";
import { useGridScroll } from "../SegmentsView/VirtualGrid";
import { ORIGIN_LETTER, seconds, timecode } from "../SegmentsView/format";
import { useOttVersion } from "../SegmentsView/paged";
import { repLabel } from "../StructureTree/dash";
import { analyzedOf, ottNodes } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { ManifestFrame, MarginCount, bringRow, copyText, rowAfter } from "./ManifestFrame";
import { originalText, playlistKey } from "./manifest";
import { columnOf, mpdRows, sameRow, textBetween, unfolded, type MpdRow } from "./mpd";
import { useColumns } from "./useColumns";
import { useComputed } from "./useComputed";
import { XmlLexer } from "./xml";

const MASTER = { type: "master" as const };
/** Pas du défilement horizontal au clavier (← et → sur une ligne sans bloc), en pixels. */
const H_STEP = 64;
/** Texte montré de la ligne qui ferme un élément replié, au plus. */
const CLOSING_MAX = 80;
const NO_FOLD: ReadonlySet<number> = new Set();

function Chevron({ open }: { open: boolean }): JSX.Element {
  return (
    <svg width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={open ? "M6 9l6 6 6-6" : "M9 6l6 6-6 6"} />
    </svg>
  );
}

/** URI coupée avant son dernier élément de chemin : la fin reste lisible dans une vue étroite. */
function Uri({ uri }: { uri: string }): JSX.Element {
  const path = uri.search(/[?#]/);
  const cut = uri.lastIndexOf("/", path < 0 ? uri.length : path) + 1;
  return (
    <span className="mf-comp-uri">
      <span className="mf-comp-head">{uri.slice(0, cut)}</span>
      <span className="mf-comp-tail">{uri.slice(cut)}</span>
    </span>
  );
}

/** Representation choisie : dans l'arbre, à défaut celle qui est analysée. */
function chosenRep(manifest: StructureNode, chosen: string | null): { variant: number | null; dash: DashRepInfo } | null {
  const refOf = (c: StructureNode): string | null => {
    const k = c.kind;
    if (k.type === "variant") return playlistKey({ type: "variant", variant: k.variant });
    return k.type === "rendition" ? playlistKey({ type: "rendition", rendition: k.rendition }) : null;
  };
  const node = ottNodes(manifest).find((c) => chosen !== null && refOf(c) === chosen) ?? analyzedOf(manifest);
  const k = node?.kind;
  if ((k?.type !== "variant" && k?.type !== "rendition") || k.dash == null) return null;
  return { variant: k.type === "variant" ? k.variant : null, dash: k.dash };
}

export function MpdView({ manifest, compact = false }: { manifest: StructureNode; compact?: boolean }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const store = useAppStore();
  const session = useApp((s) => s.sessionId);
  // Le même MPD d'une analyse à l'autre : ses replis et sa position sont gardés.
  const owner = String(useApp(manifestSession) ?? "");
  const file = useApp((s) => s.session?.file?.name ?? null);
  const target = useApp((s) => s.manifestTarget);
  const version = useOttVersion();
  const live = manifest.kind.type === "manifest" && manifest.kind.live;

  const [attempt, setAttempt] = useState(0);
  const q = useEngineQuery("manifest_text", session === null ? null : { session, playlist: MASTER }, { version, attempt });
  // Texte montré : la réponse, ou la dernière de ce MPD pendant une relecture.
  const [kept, setKept] = useState<{ owner: string; value: ManifestText } | null>(null);
  if (q.status === "ready" && kept?.value !== q.value) setKept({ owner, value: q.value });
  const text = q.status === "ready" ? q.value : kept !== null && kept.owner === owner ? kept.value : null;
  const lines = useMemo(() => text?.lines ?? [], [text]);
  const lexer = useMemo(() => new XmlLexer(lines.map((x) => x.text)), [lines]);

  // Segments calculés de la Representation choisie.
  const rep = chosenRep(manifest, target?.chosen == null ? null : playlistKey(target.chosen));
  const templated = rep !== null && rep.dash.origin === "computed" && !rep.dash.index_pending;
  const computed = useComputed(session, templated ? rep.variant : null);
  const [showComputed, setShowComputed] = useState(true);
  const [blockOpen, setBlockOpen] = useState(true);

  const [folds, setFolds] = useState<{ owner: string; lines: ReadonlySet<number> }>({ owner, lines: NO_FOLD });
  const folded = folds.owner === owner ? folds.lines : NO_FOLD;

  const scroll = useGridScroll(owner);
  const scroller = useRef<HTMLDivElement | null>(null);
  const [scrollerEl, setScrollerEl] = useState<HTMLDivElement | null>(null);
  const cols = useColumns(scrollerEl, compact);
  const shown = showComputed ? computed.value : null;
  const rows = useMemo(() => mpdRows(lines, folded, cols ?? 1, shown, blockOpen), [lines, folded, cols, shown, blockOpen]);
  const win = windowFor(cols === null ? 0 : rows.length, scroll.rowH, scroll.top, scroll.viewport);

  // Ligne active (focus unique) : retrouvée après un repli, une page lue ou un changement de largeur.
  const [activeState, setActiveState] = useState<{ owner: string; row: MpdRow; index: number } | null>(null);
  const active = useMemo(() => {
    if (activeState === null || activeState.owner !== owner) return null;
    const near = rows[activeState.index];
    if (near !== undefined && sameRow(activeState.row, near)) return activeState.index;
    const at = rows.findIndex((r) => sameRow(activeState.row, r));
    return at < 0 ? null : at;
  }, [activeState, owner, rows]);
  /** « Afficher la suite » actionné : la première ligne de la page lue en prendra la place. */
  const [resume, setResume] = useState<{ index: number; from: number } | null>(null);
  const setActive = (index: number): void => {
    const row = rows[index];
    if (row !== undefined) setActiveState({ owner, row, index });
    setResume(null);
  };
  if (resume !== null && (computed.value?.next ?? 0) > resume.from) setActive(Math.min(resume.index, rows.length - 1));
  const focusRow = (i: number, center = false): void => {
    if (rows.length === 0) return;
    const to = Math.min(Math.max(0, i), rows.length - 1);
    setActive(to);
    bringRow(scroller.current, scroll, to, rows.length, center);
  };

  // Élément demandé (message du rapport) : ce qui le cache est déplié, puis sa ligne rendue active au
  // milieu de la vue, une fois les lignes et la hauteur visible connues.
  const [asked, setAsked] = useState<number | null>(null);
  if (target !== null && target.line !== null && text !== null && asked !== target.nonce) {
    setAsked(target.nonce);
    setFolds({ owner, lines: unfolded(lines, folded, target.line) });
  }
  const handled = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (target === null || target.line === null || asked !== target.nonce || handled.current === asked) return;
    if (cols === null || scroll.viewport === 0) return;
    handled.current = asked;
    const at = target.line - 1;
    const column = columnOf(lines[at], target.path);
    const i = rows.findIndex((r) => r.type === "text" && r.at === at && (column < r.to || r.last));
    if (i >= 0) queueMicrotask(() => focusRow(i, true));
  });

  const [copied, setCopied] = useState<{ owner: string; ok: boolean } | null>(null);
  if (session === null) return null;

  const toggleFold = (line: number, open: boolean): void => {
    const next = new Set(folded);
    if (open) next.delete(line);
    else next.add(line);
    setFolds({ owner, lines: next });
  };
  const revealLine = (line: number): void => filterReportByLine(store, { playlist: MASTER, line });
  /** Page suivante, demandée depuis la ligne `i`. */
  const more = (i: number): void => {
    computed.more();
    setResume({ index: i, from: computed.value?.next ?? 0 });
  };
  const activate = (i: number, key: string): void => {
    const r = rows[i];
    if (r?.type === "block") setBlockOpen(!blockOpen);
    else if (r?.type === "more") more(i);
    else if (r?.type === "text") {
      const x = lines[r.at];
      const messages = x !== undefined && x.errors + x.warnings + x.infos > 0;
      if (messages && (key === "Enter" || r.hides === null)) revealLine(r.at + 1);
      else if (r.hides !== null) toggleFold(r.at + 1, !r.open);
    }
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (rows.length === 0) return;
    const to = rowAfter(e.key, active, rows.length, scroll);
    const r = active === null ? undefined : rows[active];
    if (to !== null) focusRow(to);
    else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      const open = e.key === "ArrowRight";
      if (r?.type === "block") setBlockOpen(open);
      else if (r?.type === "text" && r.hides !== null) toggleFold(r.at + 1, open);
      else if (scroller.current !== null) scroller.current.scrollLeft = Math.max(0, scroller.current.scrollLeft + (open ? H_STEP : -H_STEP));
    } else if ((e.key === "Enter" || e.key === " ") && active !== null) activate(active, e.key);
    else return;
    e.preventDefault();
  };

  /** Sélection copiée : le texte reçu entre ses deux bouts. Dans les seules lignes calculées, telle quelle. */
  const onCopy = (e: ClipboardEvent<HTMLDivElement>): void => {
    const selection = document.getSelection();
    if (selection === null || selection.rangeCount === 0 || selection.isCollapsed) return;
    const range = selection.getRangeAt(0);
    const parts = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-src]")].filter((el) => range.intersectsNode(el));
    const first = parts[0];
    const last = parts.at(-1);
    if (first === undefined || last === undefined) return;
    /** Place du bout (`node`, `offset`) dans la ligne de `el` ; `outside` s'il n'est pas dedans. */
    const place = (el: HTMLElement, node: Node, offset: number, outside: number): number => {
      if (!el.contains(node)) return outside;
      const before = document.createRange();
      before.setStart(el, 0);
      before.setEnd(node, offset);
      return Number(el.dataset["from"]) + before.toString().length;
    };
    const from = place(first, range.startContainer, range.startOffset, Number(first.dataset["from"]));
    const to = place(last, range.endContainer, range.endOffset, Number(last.dataset["to"]));
    e.clipboardData.setData("text/plain", textBetween(lines, Number(first.dataset["src"]), from, Number(last.dataset["src"]), to));
    e.preventDefault();
  };

  const name = file ?? "MPD";
  const label = rep === null ? "" : repLabel(rep.dash, l);
  const anchorText = computed.value === null ? "" : (lines[computed.value.anchor - 1]?.text ?? "");
  /** Retrait des lignes calculées : celui de leur élément, un cran de plus. */
  const indent = { paddingLeft: `${Math.min(40, 2 * (anchorText.length - anchorText.trimStart().length)) + 4}ch` };
  const mark = (
    <span role="gridcell" className="mf-mark">
      <Tooltip content={t("manifest-computed-tip")}>
        <span className="mf-chip mono" role="img" aria-label={t("seg-origin-computed")}>
          {ORIGIN_LETTER.computed}
        </span>
      </Tooltip>
    </span>
  );

  const rowId = (i: number): string => `mf-${session}-mpd-row-${i}`;
  const renderRow = (r: MpdRow, i: number, top: number): JSX.Element => {
    const classes = ["mf-row"];
    if (i === active) classes.push("mf-active");
    const common = {
      id: rowId(i),
      role: "row",
      "aria-rowindex": i + 1,
      "aria-selected": i === active,
      style: { top },
    };
    if (r.type === "text") {
      const x = lines[r.at];
      const no = r.from === 0 ? r.at + 1 : null;
      const count = x === undefined ? 0 : x.errors + x.warnings + x.infos;
      if (no !== null && x !== undefined && x.errors > 0) classes.push("mf-has-err");
      const closing = r.open || r.hides === null || r.hides !== x?.fold_end ? "" : (lines[r.hides - 1]?.text.trim() ?? "");
      return (
        <div
          key={`t${r.at}:${r.from}`}
          {...common}
          aria-expanded={r.hides === null || no === null ? undefined : r.open}
          className={classes.join(" ")}
          data-testid="mf-line"
          data-line={r.at + 1}
          data-from={r.from}
          onClick={() => setActive(i)}
        >
          <span role="gridcell" className="mf-no mono" data-testid="mf-no" aria-hidden={no === null ? true : undefined}>
            {no ?? ""}
          </span>
          <span role="gridcell" className="mf-mark">
            {no !== null && x !== undefined && count > 0 && <MarginCount line={x} no={no} />}
          </span>
          <span role="gridcell" className="mf-text">
            {r.hides !== null && no !== null ? (
              <Tooltip content={t("manifest-dash-fold-tip")}>
                <span className="mf-fold" data-testid="mf-fold" data-fold={r.at + 1} data-open={r.open}>
                  <Chevron open={r.open} />
                </span>
              </Tooltip>
            ) : (
              <span className="mf-fold" aria-hidden="true" />
            )}
            <span className="mf-src" data-testid="mf-text" data-src={r.at} data-from={r.from} data-to={r.to} translate="no">
              {lexer.tokens(r.at, r.from, r.to).map((tok, k) => (
                <span key={k} className={`mf-tok-${tok.kind}`}>
                  {tok.text}
                </span>
              ))}
            </span>
            {!r.open && r.last && r.hides !== null && (
              <Tooltip content={t("manifest-dash-folded", { n: r.hides - r.at - 1, count: n(r.hides - r.at - 1) })}>
                <span className="mf-folded" data-testid="mf-folded" data-fold={r.at + 1} data-open={false}>
                  {`… ${closing.length > CLOSING_MAX ? "" : closing}`}
                </span>
              </Tooltip>
            )}
          </span>
        </div>
      );
    }
    classes.push("mf-comp");
    const no = <span role="gridcell" className="mf-no" data-testid="mf-no" aria-hidden="true" />;
    if (r.type === "segment") {
      const s = r.segment;
      return (
        <div key={`s${s.rank}`} {...common} className={classes.join(" ")} data-testid="mf-computed" data-rank={s.rank} onClick={() => setActive(i)}>
          {no}
          {mark}
          <span role="gridcell" className="mf-text" style={indent} translate="no">
            <Tooltip content={s.uri}>
              <Uri uri={s.uri} />
            </Tooltip>
            {s.number !== null && <span className="mf-comp-value">{`$Number$ ${s.number}`}</span>}
            {s.time !== null && <span className="mf-comp-value">{`$Time$ ${s.time}`}</span>}
            <span className="mf-comp-value">{timecode(s.start_s)}</span>
            <span className="mf-comp-value">{seconds(s.duration_s, l)}</span>
          </span>
        </div>
      );
    }
    const total = computed.value?.total ?? 0;
    const segments = t(live ? "tree-dash-segments-computed-window" : "tree-dash-segments-computed", { n: total, count: n(total) });
    const capped = computed.value?.capped === true ? ` · ${t("manifest-computed-capped")}` : "";
    const block = r.type === "block";
    return (
      <div
        key={r.type}
        {...common}
        aria-expanded={block ? blockOpen : undefined}
        className={[...classes, "mf-block"].join(" ")}
        data-testid={block ? "mf-block" : "mf-more"}
        onClick={() => {
          setActive(i);
          if (block) setBlockOpen(!blockOpen);
          else more(i);
        }}
      >
        {no}
        {mark}
        <span role="gridcell" className="mf-text mf-block-label" style={indent}>
          {block && <Chevron open={blockOpen} />}
          {block ? `${label} · ${segments}${capped}` : t("manifest-computed-more", { count: n(r.left) })}
        </span>
      </div>
    );
  };

  let body: JSX.Element;
  if (text === null) {
    body = q.status === "error" ? <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} /> : <LoadingState />;
  } else {
    const visible: JSX.Element[] = [];
    for (let i = win.first; i <= win.last; i++) {
      const r = rows[i];
      if (r !== undefined) visible.push(renderRow(r, i, win.top + (i - win.first) * scroll.rowH));
    }
    const failure = q.status === "error" ? { error: q.error, retry: () => setAttempt((a) => a + 1) } : computed.error === null ? null : { error: computed.error, retry: computed.more };
    body = (
      <Tooltip content={t("manifest-dash-text-tip")} hover={false}>
        <div
          role="grid"
          aria-readonly="true"
          aria-label={t("manifest-dash-text")}
          aria-rowcount={rows.length}
          aria-activedescendant={active !== null && active >= win.first && active <= win.last ? rowId(active) : undefined}
          aria-busy={q.status === "loading" ? true : undefined}
          tabIndex={0}
          className="mf-grid mf-mpd"
          data-testid="mf-text-area"
          onKeyDown={onKeyDown}
          onCopy={onCopy}
          onClick={(e) => {
            // Compteur de la marge et repli (clic délégué ; la ligne est déjà rendue active).
            e.currentTarget.focus({ preventScroll: true });
            const el = (e.target as HTMLElement).closest<HTMLElement>("[data-reveal], [data-fold]");
            if (el === null) return;
            if (el.dataset["fold"] !== undefined) toggleFold(Number(el.dataset["fold"]), el.dataset["open"] === "false");
            else revealLine(Number(el.dataset["reveal"]));
          }}
        >
          {failure !== null && (
            <div className="mf-alert">
              <ViewError error={failure.error} onRetry={failure.retry} />
            </div>
          )}
          <div
            ref={(el) => {
              scroller.current = el;
              scroll.attach(el);
              setScrollerEl(el);
            }}
            className="mf-scroller"
            data-testid="mf-scroller"
            onScroll={(e) => scroll.setTop(e.currentTarget.scrollTop)}
          >
            <div role="rowgroup" className="mf-sizer" style={{ height: win.height }}>
              {visible}
            </div>
          </div>
        </div>
      </Tooltip>
    );
  }

  /** Ce qui manque pour montrer des segments calculés, quand il y en aurait. */
  const anyTemplate = ottNodes(manifest).some((c) => (c.kind.type === "variant" || c.kind.type === "rendition") && c.kind.dash?.origin === "computed");
  const note =
    rep === null
      ? anyTemplate
        ? t("manifest-computed-choose")
        : null
      : rep.dash.index_pending
        ? `${label} · ${t("tree-dash-segments-pending")}`
        : templated && rep.variant === null
          ? t("manifest-computed-video")
          : null;
  return (
    <ManifestFrame
      compact={compact}
      playlist="master"
      text={text}
      copyTip={t("manifest-dash-copy-tip")}
      copied={copied !== null && copied.owner === owner ? copied.ok : null}
      onCopy={() => copyText(originalText(lines), (ok) => setCopied({ owner, ok }))}
      totalIds={{ err: "manifest-dash-count-errors", warn: "manifest-dash-count-warnings", info: "manifest-dash-count-infos" }}
      legend={
        <span className="mf-legend-item mf-comp-sample">
          <span className="mf-chip mono" aria-hidden="true">
            {ORIGIN_LETTER.computed}
          </span>
          {t("seg-origin-computed")}
        </span>
      }
      tools={
        <>
          <span className="mf-file" translate="no" data-testid="mf-file">
            {name}
          </span>
          {computed.value !== null && (
            <Tooltip content={t("manifest-show-computed-tip")}>
              <label className="mf-check">
                <input
                  type="checkbox"
                  checked={showComputed}
                  data-testid="mf-show-computed"
                  onChange={(e) => setShowComputed(e.currentTarget.checked)}
                />
                {t("manifest-show-computed")}
              </label>
            </Tooltip>
          )}
          {note !== null && (
            <span className="mf-note" data-testid="mf-computed-note">
              {note}
            </span>
          )}
        </>
      }
    >
      {body}
    </ManifestFrame>
  );
}
