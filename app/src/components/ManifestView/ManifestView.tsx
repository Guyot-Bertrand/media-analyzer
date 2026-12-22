// Onglet Manifeste (ManifestView.dc.html, M8Manifeste.dc.html ; UI.MANIFEST.01, HLS.RECON.07) :
// texte d'une playlist du manifeste (maître, variante ou rendu : celle choisie dans l'arbre, dans le
// sélecteur de la vue, ou celle d'un message du rapport), en chasse fixe et jamais modifiable.
// Gouttière des numéros de ligne du fichier ; marge des messages du rapport (LED de la gravité et
// nombre ; clic ou Entrée : le message le plus grave de la ligne est sélectionné dans le rapport).
// Les segments reconstitués sont des lignes synthétiques insérées à leur place : sans numéro, avec
// la marque « R », en italique sur fond hachuré (jeton `--origin-reconstructed-text`), groupées en
// blocs repliables ; « Afficher les lignes reconstituées » (coché par défaut) les retire toutes et
// laisse le texte d'origine exact. Liste virtualisée (une playlist de 1 800 segments et plus, ou en
// direct, reste fluide), focus unique (`aria-activedescendant`).
//
// Identifiants d'URL : le moteur rend le texte reçu tel quel ; l'affichage et la copie masquent
// l'`user:pass@` des URI qu'il contient (`hideUserinfo`), seule différence avec le fichier.
import { MAX_PAGE, type ManifestRef, type ManifestText, type ReportFrom, type ReportPage, type ReportRow, type StructureNode } from "@contract";
import { useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type JSX, type KeyboardEvent } from "react";
import { asFailure } from "../../api/errors";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { hideUserinfo, stripUserinfo } from "../OpenUrlDialog/url";
import { messageToReveal, revealInReport } from "../ReportTable/reveal";
import { scrollTopFor, windowFor } from "../ReportTable/pages";
import { useGridScroll } from "../SegmentsView/VirtualGrid";
import { useOttVersion } from "../SegmentsView/paged";
import { LED_OF_STATE } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import {
  blocksOf,
  defaultPlaylist,
  originalText,
  playlistKey,
  playlistName,
  playlistsOf,
  shownRows,
  tokensOf,
  type ShownRow,
} from "./manifest";
import "./ManifestView.css";

/** Pages du rapport (famille HLS) parcourues au plus pour trouver les messages d'une ligne. */
const MAX_SCAN_PAGES = 40;

/** LED de la marge : la gravité la plus haute des messages de la ligne. */
function marginLed(e: number, w: number): LedState {
  return e > 0 ? "err" : w > 0 ? "warn" : "info";
}

/** Pas du défilement horizontal au clavier (← et → sur une ligne de texte), en pixels. */
const H_STEP = 64;

/**
 * Messages du rapport (famille HLS) qui citent la ligne `line` de la playlist `playlist`, lus par
 * pages dans l'ordre d'arrivée ; le plus grave, puis le plus ancien, ou `null`.
 */
async function lineMessage(
  query: ReturnType<typeof useClient>["query"],
  session: number,
  playlist: ManifestRef,
  line: number,
  signal: AbortSignal,
): Promise<ReportRow | null> {
  const key = playlistKey(playlist);
  const found: ReportRow[] = [];
  let from: ReportFrom = { type: "start" };
  for (let page = 0; page < MAX_SCAN_PAGES; page++) {
    const p: ReportPage = await query("report_page", { session, filter: { families: ["hls"] }, from, limit: MAX_PAGE }, { signal });
    for (const r of p.rows) {
      if (r.manifest !== undefined && r.manifest.line === line && playlistKey(r.manifest.playlist) === key) found.push(r);
    }
    const last = p.rows[p.rows.length - 1];
    if (last === undefined || p.rows.length < MAX_PAGE) break;
    from = { type: "after", seq: last.seq };
  }
  return messageToReveal(found);
}

export function ManifestView({ manifest, compact = false }: { manifest: StructureNode; compact?: boolean }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const session = useApp((s) => s.sessionId);
  const target = useApp((s) => s.manifestTarget);
  const version = useOttVersion();

  // Playlist montrée : la demandée (arbre, sélecteur, rapport) si le manifeste l'a, sinon la variante
  // analysée, sinon la maître.
  const playlists = playlistsOf(manifest);
  const asked = target === null ? null : playlists.find((p) => playlistKey(p.ref) === playlistKey(target.playlist));
  const playlist = asked?.ref ?? defaultPlaylist(manifest);
  const key = playlistKey(playlist);
  const owner = `${session ?? ""}|${key}`;

  const [attempt, setAttempt] = useState(0);
  const q = useEngineQuery("manifest_text", session === null ? null : { session, playlist }, { version, attempt });
  // Texte montré : la réponse, ou la dernière de cette playlist pendant une relecture (jamais celle
  // d'une autre playlist sous le nom de celle-ci).
  const [kept, setKept] = useState<{ owner: string; value: ManifestText } | null>(null);
  if (q.status === "ready" && (kept === null || kept.owner !== owner || kept.value !== q.value)) setKept({ owner, value: q.value });
  const text = q.status === "ready" ? q.value : kept !== null && kept.owner === owner ? kept.value : null;

  const [showRecon, setShowRecon] = useState(true);
  const [collapsed, setCollapsed] = useState<{ owner: string; blocks: ReadonlySet<number> }>({ owner, blocks: new Set() });
  const collapsedBlocks = useMemo(() => (collapsed.owner === owner ? collapsed.blocks : new Set<number>()), [collapsed, owner]);
  const lines = useMemo(() => text?.lines ?? [], [text]);
  const blocks = useMemo(() => blocksOf(lines), [lines]);
  const rows = useMemo(() => shownRows(lines, blocks, showRecon, collapsedBlocks), [lines, blocks, showRecon, collapsedBlocks]);
  const originals = useMemo(() => lines.filter((x) => x.kind.type === "original").length, [lines]);
  const totals = useMemo(
    () =>
      lines.reduce(
        (a, x) => ({ errors: a.errors + x.errors, warnings: a.warnings + x.warnings, infos: a.infos + x.infos }),
        { errors: 0, warnings: 0, infos: 0 },
      ),
    [lines],
  );

  // Ligne active (focus unique de la liste) ; propre à la playlist affichée.
  const [activeState, setActiveState] = useState<{ owner: string; row: number } | null>(null);
  const active = activeState !== null && activeState.owner === owner && activeState.row < rows.length ? activeState.row : null;
  const scroll = useGridScroll(owner);
  const scroller = useRef<HTMLDivElement | null>(null);
  const { rowH, viewport } = scroll;
  const win = windowFor(rows.length, rowH, scroll.top, viewport);
  const [notice, setNotice] = useState<{ owner: string; text: string } | null>(null);
  const [copied, setCopied] = useState<{ owner: string; ok: boolean } | null>(null);
  // Lecture en cours des messages d'une ligne (abandonnée par la suivante).
  const revealRef = useRef<AbortController | null>(null);
  const radios = useRef(new Map<string, HTMLButtonElement>());

  /** Ligne `i` active et ramenée dans la vue (`center` : au milieu, pour un saut depuis le rapport). */
  const focusRow = (i: number, center = false): void => {
    if (rows.length === 0) return;
    const to = Math.min(Math.max(0, i), rows.length - 1);
    setActiveState({ owner, row: to });
    const el = scroller.current;
    if (el === null) return;
    // Saut depuis le rapport : la ligne au milieu de la vue (la ligne d'une demi-vue plus bas, mise
    // en bas de la vue depuis le haut de la liste).
    const half = Math.floor(viewport / rowH / 2);
    const raw = center
      ? scrollTopFor(Math.min(rows.length - 1, to + half), rows.length, rowH, 0, viewport)
      : scrollTopFor(to, rows.length, rowH, el.scrollTop, viewport);
    const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
    if (el.scrollTop !== st) el.scrollTop = st;
    scroll.setTop(st);
  };

  // Ligne demandée (message du rapport) : rendue active et visible une fois le texte de sa playlist lu.
  const handled = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (target === null || target.line === null || handled.current === target.nonce) return;
    if (playlistKey(target.playlist) !== key || text === null) return;
    const at = rows.findIndex((r) => r.type === "line" && r.line.kind.type === "original" && r.line.kind.line === target.line);
    handled.current = target.nonce;
    // Après la mise en page (hauteur défilable de la liste lue).
    if (at >= 0) queueMicrotask(() => focusRow(at, true));
  });

  if (session === null) return null;

  const pick = (ref: ManifestRef): void => store.getState().showManifest(ref, null);
  const toggleBlock = (b: number, open?: boolean): void => {
    const next = new Set(collapsedBlocks);
    const willOpen = open ?? next.has(b);
    if (willOpen) next.delete(b);
    else next.add(b);
    setCollapsed({ owner, blocks: next });
  };
  /** Message le plus grave de la ligne, sélectionné dans le rapport (rouvert s'il est replié). */
  const revealLine = (line: number): void => {
    revealRef.current?.abort();
    const ctrl = new AbortController();
    revealRef.current = ctrl;
    setNotice(null);
    lineMessage(client.query.bind(client), session, playlist, line, ctrl.signal).then(
      (row) => {
        if (ctrl.signal.aborted) return;
        if (row === null) setNotice({ owner, text: t("manifest-reveal-none", { line: n(line) }) });
        else revealInReport(store, row);
      },
      (e: unknown) => {
        if (ctrl.signal.aborted) return;
        setNotice({ owner, text: hideUserinfo(failureText(asFailure(e)).message) });
      },
    );
  };
  const open = (i: number): void => {
    const r = rows[i];
    if (r === undefined) return;
    if (r.type === "block") toggleBlock(r.block);
    else if (r.line.kind.type === "original" && r.line.errors + r.line.warnings + r.line.infos > 0) revealLine(r.line.kind.line);
  };
  const copy = (): void => {
    const done = (ok: boolean): void => setCopied({ owner, ok });
    if (text === null || typeof navigator === "undefined" || navigator.clipboard === undefined) {
      done(false);
      return;
    }
    navigator.clipboard.writeText(originalText(text.lines, hideUserinfo)).then(
      () => done(true),
      () => done(false),
    );
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (rows.length === 0) return;
    const page = Math.max(1, Math.floor(viewport / rowH));
    const at = active ?? -1;
    const r = active === null ? undefined : rows[active];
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
        focusRow(rows.length - 1);
        break;
      case "ArrowRight":
      case "ArrowLeft": {
        if (r?.type === "block") {
          toggleBlock(r.block, e.key === "ArrowRight");
          break;
        }
        // Ligne de texte : défilement horizontal (fin d'une longue ligne lisible au clavier).
        const el = scroller.current;
        if (el === null) return;
        el.scrollLeft = Math.max(0, el.scrollLeft + (e.key === "ArrowRight" ? H_STEP : -H_STEP));
        break;
      }
      case "Enter":
      case " ":
        if (active === null) return;
        open(active);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  const rowId = (i: number): string => `mf-${session}-${key.replace(/[^a-z0-9]/gi, "-")}-row-${i}`;
  const renderRow = (r: ShownRow, i: number, top: number): JSX.Element => {
    const classes = ["mf-row"];
    if (i === active) classes.push("mf-active");
    const style: CSSProperties = { top };
    if (r.type === "block") {
      classes.push("mf-recon", "mf-block");
      const label = t("manifest-block", { n: r.segments, count: n(r.segments) });
      return (
        <div
          key={`b${r.block}`}
          id={rowId(i)}
          role="row"
          aria-rowindex={i + 1}
          aria-expanded={r.open}
          aria-selected={i === active}
          className={classes.join(" ")}
          style={style}
          data-testid="mf-block"
          onClick={(e) => {
            setActiveState({ owner, row: i });
            e.currentTarget.closest<HTMLElement>('[role="grid"]')?.focus({ preventScroll: true });
            toggleBlock(r.block);
          }}
        >
          <span role="gridcell" className="mf-no" />
          <span role="gridcell" className="mf-mark">
            <Tooltip content={t("manifest-reconstructed-tip")}>
              <span className="mf-chip mono" role="img" aria-label={t("manifest-reconstructed-mark")}>
                R
              </span>
            </Tooltip>
          </span>
          <span role="gridcell" className="mf-text mf-block-label">
            <svg width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d={r.open ? "M6 9l6 6 6-6" : "M9 6l6 6-6 6"} />
            </svg>
            {label}
          </span>
        </div>
      );
    }
    const x = r.line;
    const recon = x.kind.type === "reconstructed";
    if (recon) classes.push("mf-recon");
    const count = x.errors + x.warnings + x.infos;
    if (x.errors > 0) classes.push("mf-has-err");
    const shown = hideUserinfo(x.text);
    const lineNo = x.kind.type === "original" ? x.kind.line : null;
    const led = marginLed(x.errors, x.warnings);
    return (
      <div
        key={`l${r.at}`}
        id={rowId(i)}
        role="row"
        aria-rowindex={i + 1}
        aria-selected={i === active}
        className={classes.join(" ")}
        style={style}
        data-testid="mf-line"
        data-origin={recon ? "reconstructed" : "original"}
        data-line={lineNo ?? undefined}
        onClick={(e) => {
          setActiveState({ owner, row: i });
          e.currentTarget.closest<HTMLElement>('[role="grid"]')?.focus({ preventScroll: true });
        }}
      >
        <span role="gridcell" className="mf-no mono" data-testid="mf-no" aria-hidden={lineNo === null ? true : undefined}>
          {lineNo === null ? "" : lineNo}
        </span>
        <span role="gridcell" className="mf-mark">
          {recon && (
            <Tooltip content={t("manifest-reconstructed-tip")}>
              <span className="mf-chip mono" role="img" aria-label={t("manifest-reconstructed-mark")} data-testid="mf-recon-mark">
                R
              </span>
            </Tooltip>
          )}
          {count > 0 && lineNo !== null && (
            <Tooltip content={t("manifest-margin-tip", { errors: x.errors, warnings: x.warnings, infos: x.infos, line: n(lineNo) })}>
              <span className={`mf-count mf-count-${led}`} data-testid="mf-count" data-reveal={lineNo}>
                <Led state={led} size={10} label={t(LED_LABEL_IDS[led])} />
                <span className="mono">{n(count)}</span>
              </span>
            </Tooltip>
          )}
        </span>
        <span role="gridcell" className="mf-text" data-testid="mf-text">
          {tokensOf(shown).map((tok, k) => (
            <span key={k} className={`mf-tok-${tok.kind}`}>
              {tok.text}
            </span>
          ))}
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
      if (r !== undefined) visible.push(renderRow(r, i, win.top + (i - win.first) * rowH));
    }
    body = (
      <Tooltip content={t("manifest-text-tip")} hover={false}>
        <div
          role="grid"
          aria-readonly="true"
          aria-label={t("manifest-text", { playlist: playlistName(playlist, manifest, t, l) })}
          aria-rowcount={rows.length}
          aria-activedescendant={active !== null && active >= win.first && active <= win.last ? rowId(active) : undefined}
          aria-busy={q.status === "loading" ? true : undefined}
          tabIndex={0}
          className="mf-grid"
          data-testid="mf-text-area"
          onKeyDown={onKeyDown}
          onClick={(e) => {
            // Compteur de la marge (clic délégué ; la ligne est déjà rendue active par son clic).
            const mark = (e.target as HTMLElement).closest<HTMLElement>("[data-reveal]");
            if (mark !== null) revealLine(Number(mark.dataset["reveal"]));
          }}
        >
          {q.status === "error" && (
            <div className="mf-alert" role="alert">
              <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} />
            </div>
          )}
          <div
            ref={(el) => {
              scroller.current = el;
              scroll.attach(el);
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

  // Sélecteur des playlists : radios à tabulation itinérante (←, →, Début, Fin).
  const onRadioKey = (e: KeyboardEvent<HTMLButtonElement>, i: number): void => {
    const k = playlists.length;
    const next =
      e.key === "ArrowRight" || e.key === "ArrowDown"
        ? (i + 1) % k
        : e.key === "ArrowLeft" || e.key === "ArrowUp"
          ? (i - 1 + k) % k
          : e.key === "Home"
            ? 0
            : e.key === "End"
              ? k - 1
              : null;
    if (next === null) return;
    e.preventDefault();
    const p = playlists[next];
    if (p === undefined) return;
    pick(p.ref);
    radios.current.get(playlistKey(p.ref))?.focus();
  };

  const hasRecon = blocks.length > 0;
  const shownNotice = notice !== null && notice.owner === owner ? notice.text : null;
  const copyState = copied !== null && copied.owner === owner ? copied : null;
  const counters: [LedState, number, string][] = [
    ["err", totals.errors, "manifest-count-errors"],
    ["warn", totals.warnings, "manifest-count-warnings"],
    ["info", totals.infos, "manifest-count-infos"],
  ];
  return (
    <div className={compact ? "mf compact" : "mf"} data-testid="manifest-view" data-playlist={key}>
      <div role="toolbar" aria-label={t("manifest-toolbar")} className="mf-toolbar">
        <Tooltip content={t("manifest-playlist-tip")} hover={false}>
          <div role="radiogroup" aria-label={t("manifest-playlist")} className="mf-playlists">
            {playlists.map((p, i) => {
              const pk = playlistKey(p.ref);
              const on = pk === key;
              const name = playlistName(p.ref, manifest, t, l);
              const state = p.node?.state;
              const led = state === "error" || state === "warning" ? LED_OF_STATE[state] : null;
              return (
                <Tooltip key={pk} content={t("manifest-playlist-item-tip", { playlist: name })}>
                  <button
                    ref={(el) => {
                      if (el === null) radios.current.delete(pk);
                      else radios.current.set(pk, el);
                    }}
                    type="button"
                    role="radio"
                    aria-checked={on}
                    tabIndex={on ? 0 : -1}
                    className="mf-pl"
                    data-testid="mf-playlist"
                    data-playlist={pk}
                    onClick={() => pick(p.ref)}
                    onKeyDown={(e) => onRadioKey(e, i)}
                  >
                    <span translate="no">{name}</span>
                    {led !== null && <Led state={led} size={9} label={t(LED_LABEL_IDS[led])} />}
                  </button>
                </Tooltip>
              );
            })}
          </div>
        </Tooltip>
        {hasRecon && (
          <Tooltip content={t("manifest-show-reconstructed-tip")}>
            <label className="mf-check">
              <input
                type="checkbox"
                checked={showRecon}
                data-testid="mf-show-recon"
                onChange={(e) => setShowRecon(e.currentTarget.checked)}
              />
              {t("manifest-show-reconstructed")}
            </label>
          </Tooltip>
        )}
        <div className="mf-spacer" />
        <Tooltip content={t("manifest-readonly-tip")}>
          <span className="mf-ro" role="note" tabIndex={0} data-testid="mf-readonly">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z" />
            </svg>
            {t("manifest-readonly")}
          </span>
        </Tooltip>
        {text !== null && (
          <span className="mf-meta mono" data-testid="mf-lines">
            {t("manifest-lines", { n: originals, count: n(originals) })}
          </span>
        )}
        <Tooltip content={t("manifest-copy-tip")}>
          <button
            type="button"
            className="mf-icon-button"
            aria-label={t("manifest-copy")}
            aria-disabled={text === null ? true : undefined}
            data-testid="mf-copy"
            onClick={() => {
              if (text !== null) copy();
            }}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M9 9h11v11H9zM5 15H4V4h11v1" />
            </svg>
          </button>
        </Tooltip>
      </div>
      <div className="mf-urlbar">
        <span className="mf-url mono" translate="no" data-testid="mf-url">
          {text === null ? "" : stripUserinfo(text.uri)}
        </span>
        <span className="mf-status" role="status">
          {copyState !== null ? t(copyState.ok ? "manifest-copied" : "manifest-copy-failed") : ""}
          {shownNotice ?? ""}
        </span>
        <div className="mf-spacer" />
        {text !== null &&
          counters.map(([led, v, id]) => (
            <Tooltip key={led} content={t(id, { n: v, count: n(v) })}>
              <span className="mf-total" data-testid={`mf-total-${led}`} tabIndex={0}>
                <Led state={led} size={10} label={t(id, { n: v, count: n(v) })} />
                <span className="mono">{n(v)}</span>
              </span>
            </Tooltip>
          ))}
      </div>
      <div className="mf-body">{body}</div>
      <div className="mf-legend" data-testid="mf-legend">
        <span className="mf-legend-item">
          <span className="mf-legend-no mono" aria-hidden="true">
            37
          </span>
          {t("manifest-legend-line")}
        </span>
        <span className="mf-legend-item mf-recon-sample">
          <span className="mf-chip mono" aria-hidden="true">
            R
          </span>
          {t("manifest-reconstructed-mark")}
        </span>
        <span className="mf-legend-item">
          <Led state="err" size={10} label={t(LED_LABEL_IDS.err)} />
          {t("manifest-legend-margin")}
        </span>
      </div>
    </div>
  );
}
