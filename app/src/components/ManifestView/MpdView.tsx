// Vue Manifeste d'un MPD (ManifestView.dc.html `source="dash"`, M8cDASH ; UI.DASH.MANIFEST.01) : le
// XML tel que reçu, coloré, numéroté, messages du rapport en marge. Une ligne plus large que la vue
// (MPD sur une seule ligne) est coupée à l'affichage seulement, son numéro sur le premier morceau.
// Éléments repliables d'après le moteur (`fold_end`) : clic sur le chevron, ← et →.
// Sous la ligne que désigne le moteur (`anchor_line`), les segments calculés de la Representation
// choisie dans l'arbre (à défaut, analysée) : lignes synthétiques sans numéro, trame de points et
// « C », lues par pages ; « Afficher les segments calculés » les retire et laisse le MPD exact.
// Choisir une Representation, ou le MPD, dans l'arbre amène ce bloc à l'écran ; rien d'autre ne fait
// défiler : une page lue ou retirée plus haut laisse en place ce que l'on regarde.
// Choix, pages lues, place, ligne active, replis et case sont dans le store (`mpdView`), par manifeste :
// ni une analyse, ni une annulation, ni un autre onglet ne les perd ; une demande honorée n'est pas rejouée.
// Le texte est lu une fois ; les messages par ligne le sont à part, à chaque changement du rapport.
// Un message du rapport mène à son élément, déplié s'il le faut. La copie d'une sélection rend le
// texte reçu : lignes repliées comprises, segments calculés exclus.
import type { DashRepInfo, Event, LineCounts, ManifestRef, ManifestText, SessionId, StructureNode } from "@contract";
import { useCallback, useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type JSX, type KeyboardEvent } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import type { ChosenRep } from "../../store/app";
import { useApp, useAppStore } from "../../store/context";
import { freshMpdView, type MpdViewState } from "../../store/manifestView";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { filterReportByLine } from "../ReportTable/reveal";
import { scrollTopKeeping, windowFor } from "../ReportTable/pages";
import { useGridScroll } from "../SegmentsView/VirtualGrid";
import { ORIGIN_LETTER, seconds, timecode } from "../SegmentsView/format";
import { repLabel } from "../StructureTree/dash";
import { analyzedOf, ottNodes } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { ManifestFrame, MarginCount, bringRow, copyText, rowAfter, totalOf } from "./ManifestFrame";
import { originalText, playlistKey } from "./manifest";
import { anchorOf, columnOf, mpdRows, placeAt, placeOf, rowAtPlace, sameRow, textBetween, unfolded, type MpdRow } from "./mpd";
import { useColumns } from "./useColumns";
import { useComputed } from "./useComputed";
import { useKeptPlace } from "./useKeptPlace";
import { XmlLexer } from "./xml";

const MASTER = { type: "master" as const };
/** Pas du défilement horizontal au clavier (← et → sur une ligne sans bloc), en pixels. */
const H_STEP = 64;
/** Texte montré de la ligne qui ferme un élément replié, au plus. */
const CLOSING_MAX = 80;
const NO_ROWS: MpdRow[] = [];

/** Ces événements peuvent changer les messages par ligne de la session `session`. */
const countsMayChange = (session: number | null) => (e: Event): boolean => {
  if (e.type === "resync") return true;
  if (e.type === "job") return e.job.session === session && e.job.state === "done";
  return (e.type === "report_counts" || e.type === "structure_changed") && e.session === session;
};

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
function chosenRep(manifest: StructureNode, chosen: ChosenRep | null): { ref: ManifestRef; dash: DashRepInfo } | null {
  if (chosen === "other") return null;
  const repOf = (node: StructureNode | null): { ref: ManifestRef; dash: DashRepInfo } | null => {
    const k = node?.kind;
    if (k?.type === "variant" && k.dash != null) return { ref: { type: "variant", variant: k.variant }, dash: k.dash };
    if (k?.type === "rendition" && k.dash != null) return { ref: { type: "rendition", rendition: k.rendition }, dash: k.dash };
    return null;
  };
  const key = chosen === null ? null : playlistKey(chosen);
  const found = ottNodes(manifest)
    .map(repOf)
    .find((r) => r !== null && playlistKey(r.ref) === key);
  return found ?? repOf(analyzedOf(manifest));
}

/** `owner` : le manifeste (`manifestSession`), le même d'une analyse à l'autre ; un autre remonte la vue. */
export function MpdView({ manifest, owner, compact = false }: { manifest: StructureNode; owner: SessionId; compact?: boolean }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const store = useAppStore();
  const session = useApp((s) => s.sessionId);
  const stored = useApp((s) => s.mpdView);
  const fresh = useMemo(() => freshMpdView(owner), [owner]);
  const { folded, blockOpen, showComputed, active: activeState, resume, served, place } = stored?.owner === owner ? stored : fresh;
  const keep = (change: Partial<MpdViewState>): void => store.getState().keepMpdView(owner, () => change);
  const file = useApp((s) => s.session?.file?.name ?? null);
  const target = useApp((s) => s.manifestTarget);
  const live = manifest.kind.type === "manifest" && manifest.kind.live;

  const [attempt, setAttempt] = useState(0);
  const q = useEngineQuery("manifest_text", session === null ? null : { session, playlist: MASTER }, { attempt });
  // Texte montré : la réponse, ou la dernière de ce MPD pendant une relecture.
  const [kept, setKept] = useState<ManifestText | null>(null);
  if (q.status === "ready" && kept !== q.value) setKept(q.value);
  const text = q.status === "ready" ? q.value : kept;
  const lines = useMemo(() => text?.lines ?? [], [text]);
  const lexer = useMemo(() => new XmlLexer(lines.map((x) => x.text)), [lines]);

  // Messages par ligne : les derniers lus ; avant eux, ceux de la réponse qui porte le texte.
  const [countsAttempt, setCountsAttempt] = useState(0);
  const countsQuery = useEngineQuery("manifest_counts", session === null ? null : { session, playlist: MASTER }, {
    refreshOn: countsMayChange(session),
    attempt: countsAttempt,
  });
  // D'une session à la suivante, les derniers compteurs lus, jamais ceux du texte, plus anciens.
  const read = valueOf(countsQuery);
  const [keptCounts, setKeptCounts] = useState(read);
  if (read !== null && read !== keptCounts) setKeptCounts(read);
  const latest = read ?? keptCounts;
  const counts = useMemo(() => {
    const all: LineCounts[] = latest?.lines ?? lines.map((x, i) => ({ line: i + 1, errors: x.errors, warnings: x.warnings, infos: x.infos }));
    return new Map(all.filter((c) => c.errors + c.warnings + c.infos > 0).map((c) => [c.line, c]));
  }, [latest, lines]);

  // Segments calculés de la Representation choisie.
  const rep = chosenRep(manifest, target?.chosen ?? null);
  const templated = rep !== null && rep.dash.origin === "computed" && !rep.dash.index_pending;
  const computed = useComputed(session, owner, templated ? rep.ref : null);

  const scroll = useGridScroll(null);
  const scroller = useRef<HTMLDivElement | null>(null);
  const [scrollerEl, setScrollerEl] = useState<HTMLDivElement | null>(null);
  const cols = useColumns(scrollerEl, compact);
  const shown = showComputed ? computed.value : null;
  // Rien n'est découpé avant que la largeur soit connue.
  const rows = useMemo(() => (cols === null ? NO_ROWS : mpdRows(lines, folded, cols, shown, blockOpen)), [lines, folded, cols, shown, blockOpen]);
  const win = windowFor(rows.length, scroll.rowH, scroll.top, scroll.viewport);

  // Ligne active (focus unique) : retrouvée après un repli, une page lue ou un changement de largeur.
  const active = useMemo(() => {
    if (activeState === null) return null;
    const near = rows[activeState.index];
    if (near !== undefined && sameRow(activeState.row, near)) return activeState.index;
    const at = placeOf(rows, activeState.row);
    return at < 0 ? null : at;
  }, [activeState, rows]);
  const setActive = (index: number): void => {
    const row = rows[index];
    keep({ ...(row === undefined ? {} : { active: { row, index } }), resume: null });
  };
  const repKey = rep === null ? "" : playlistKey(rep.ref);
  const focusRow = (i: number, center = false): void => {
    if (rows.length === 0) return;
    const to = Math.min(Math.max(0, i), rows.length - 1);
    setActive(to);
    bringRow(scroller.current, scroll, to, rows.length, center);
  };

  // Lignes ajoutées ou retirées au-dessus (segments d'une autre Representation, largeur changée) : la
  // ligne active si elle est du texte à l'écran, sinon la première visible, garde sa hauteur.
  const laid = useRef<{ rows: readonly MpdRow[]; active: number | null }>({ rows: NO_ROWS, active: null });
  useLayoutEffect(() => {
    const was = laid.current;
    laid.current = { rows, active };
    const el = scroller.current;
    if (was.rows === rows || was.rows.length === 0 || rows.length === 0 || el === null) return;
    const seen = windowFor(was.rows.length, scroll.rowH, scroll.top, scroll.viewport);
    let from = seen.first;
    if (was.active !== null && was.active >= seen.first && was.active < seen.last && was.rows[was.active]?.type === "text") from = was.active;
    const kept = anchorOf(was.rows, rows, from);
    if (kept === null || kept.to === kept.from) return;
    const top = scrollTopKeeping(kept.from, was.rows.length, { row: kept.to, count: rows.length }, scroll.rowH, scroll.top, scroll.viewport);
    el.scrollTop = top;
    scroll.setTop(top);
  });

  useLayoutEffect(() => {
    const show = (on: boolean): void => store.getState().keepMpdView(owner, () => ({ shown: on }));
    show(true);
    return () => show(false);
  }, [store, owner]);
  // Vue remontée : la place où elle a été quittée.
  useKeptPlace(
    scroller,
    scroll,
    rows.length,
    () => {
      const row = rowAtPlace(rows, place);
      return row < 0 ? null : { row, part: place?.part ?? 0 };
    },
    (row, part) => keep({ place: placeAt(rows, row, part) }),
  );

  // Page suivante lue : sa première ligne devient active.
  useLayoutEffect(() => {
    if (resume === null || resume.rep !== repKey || rows.length === 0 || (computed.value?.next ?? 0) <= resume.from) return;
    const at = rows.findIndex((r) => r.type === "segment" && r.segment.rank >= resume.from);
    setActive(at < 0 ? Math.min(resume.index, rows.length - 1) : at);
  });

  // Élément demandé (message du rapport), ou bloc des segments calculés d'une Representation choisie,
  // dès que sa première page est lue : ce qui le cache est déplié, puis sa ligne rendue active au
  // milieu de la vue, une fois les lignes et la hauteur visible connues. Segments masqués, ou aucun à
  // calculer : la vue ne bouge pas, même s'il en vient ensuite. Chaque demande est honorée une fois.
  useLayoutEffect(() => {
    if (target === null || target.nonce <= served || text === null || cols === null || scroll.viewport === 0) return;
    const line = target.line ?? shown?.anchor ?? null;
    if (line === null) {
      if (!showComputed || !templated) keep({ served: target.nonce });
      return;
    }
    const open = unfolded(lines, folded, line);
    if (open.size !== folded.size) {
      keep({ folded: open });
      return;
    }
    keep({ served: target.nonce });
    const at = target.line === null ? null : target.line - 1;
    const column = at === null ? 0 : columnOf(lines[at], target.path);
    const i = rows.findIndex((r) => (at === null ? r.type === "block" : r.type === "text" && r.at === at && (column < r.to || r.last)));
    if (i >= 0) focusRow(i, true);
  });

  const attachScroller = scroll.attach;
  const attach = useCallback(
    (el: HTMLDivElement | null): void => {
      scroller.current = el;
      attachScroller(el);
      setScrollerEl(el);
    },
    [attachScroller],
  );

  const [copied, setCopied] = useState<boolean | null>(null);
  if (session === null) return null;

  const toggleFold = (line: number, open: boolean): void => {
    const next = new Set(folded);
    if (open) next.delete(line);
    else next.add(line);
    keep({ folded: next });
  };
  const revealLine = (line: number): void => filterReportByLine(store, { playlist: MASTER, line });
  /** Page suivante, demandée depuis la ligne `i`. */
  const more = (i: number): void => {
    computed.more();
    keep({ resume: { rep: repKey, index: i, from: computed.value?.next ?? 0 } });
  };
  const activate = (i: number, key: string): void => {
    const r = rows[i];
    if (r?.type === "block") keep({ blockOpen: !blockOpen });
    else if (r?.type === "more") more(i);
    else if (r?.type === "text") {
      if (counts.has(r.at + 1) && (key === "Enter" || r.hides === null)) revealLine(r.at + 1);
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
      if (r?.type === "block") keep({ blockOpen: open });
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
      const said = no === null ? undefined : counts.get(no);
      if (said !== undefined && said.errors > 0) classes.push("mf-has-err");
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
            {said !== undefined && <MarginCount counts={said} no={said.line} />}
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
          if (block) keep({ blockOpen: !blockOpen });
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
    const failure =
      q.status === "error"
        ? { error: q.error, retry: () => setAttempt((a) => a + 1) }
        : computed.error !== null
          ? { error: computed.error, retry: computed.more }
          : countsQuery.status === "error"
            ? { error: countsQuery.error, retry: () => setCountsAttempt((a) => a + 1) }
            : null;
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
            ref={attach}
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
  let note: string | null = null;
  if (target?.chosen === "other") note = t("manifest-computed-other");
  else if (rep === null) note = anyTemplate ? t("manifest-computed-choose") : null;
  else if (rep.dash.index_pending) note = `${label} · ${t("tree-dash-segments-pending")}`;
  return (
    <ManifestFrame
      compact={compact}
      playlist="master"
      text={text}
      totals={totalOf(counts.values())}
      originals={lines.length}
      copyTip={t("manifest-dash-copy-tip")}
      copied={copied}
      onCopy={() => copyText(originalText(lines), setCopied)}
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
                  onChange={(e) => keep({ showComputed: e.currentTarget.checked })}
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
