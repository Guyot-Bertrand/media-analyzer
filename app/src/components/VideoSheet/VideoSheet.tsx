// Fiche en clair de la vidéo courante (FicheView.dc.html, UI.SHEET.01) : en-tête (vidéo, séquence de
// l'image courante et ‹ ›, règles DVB, résumé du rapport), où en est le contrôle (`SheetBanner`), puis
// sept thèmes repliables, une ligne par paramètre. La fiche ne juge rien : verdicts, raisons et comptes
// viennent du moteur (`video_sheet`). « Champ » et « Message » sont rendus à l'appelant.
import type { FieldTarget, SheetRow as Row, SheetTheme, VideoSheet as Sheet, Verdict } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { asFailure } from "../../api/errors";
import { useSessionAction } from "../../hooks/useSessionAction";
import { formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { CODEC_SHORT_NAMES, pidHex } from "../DataPanel/labels";
import { LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { goToDecode } from "../SegmentsView/format";
import { Tooltip } from "../Tooltip/Tooltip";
import { type SheetFormat, isNameOnly, valueText } from "./format";
import { gapsOf, isDvbOn, isExpected, isLeftUnjudged, noCountsId, uncountedFault } from "./check";
import { SheetBanner } from "./SheetBanner";
import { NoParameters, NoVideo } from "./SheetEmpty";
import { SheetRow, type SheetSize } from "./SheetRow";
import { useSheetShown, useSheetState } from "./SheetProvider";
import { type SheetState, useVideoSheet } from "./useVideoSheet";
import { VERDICTS, VERDICT_LABELS } from "./verdict";
import { VerdictMark } from "./VerdictMark";
import { EDGE_TEXTS, gapsText } from "./why";
import "./VideoSheet.css";

const THEMES = {
  image: "sheet-theme-image",
  rate: "sheet-theme-rate",
  coding: "sheet-theme-coding",
  colour: "sheet-theme-colour",
  hdr: "sheet-theme-hdr",
  access: "sheet-theme-access",
  bitrate: "sheet-theme-bitrate",
} as const satisfies Record<SheetTheme, string>;

/** Notes qui informent sans avertir d'un manque. */
const INFO_NOTES: ReadonlySet<string> = new Set(["syntax", "before"]);

/** Largeur (px) à partir de laquelle la valeur brute a sa colonne ; sous la seconde, verdict réduit. */
const WIDE = 1080;
const COMPACT = 600;

function useSheetSize(root: HTMLElement | null): SheetSize {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (root === null) return undefined;
    const measure = (): void => setWidth(root.clientWidth);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(root);
    return () => ro.disconnect();
  }, [root]);
  return width >= WIDE ? "wide" : width >= COMPACT ? "compact" : "narrow";
}

/** Verdict montré par l'en-tête d'un thème : une faute, une attente, une lacune, sinon conforme. */
function themeVerdict(rows: readonly Row[]): Verdict | null {
  const has = (v: Verdict): boolean => rows.some((r) => r.verdict === v);
  const first = (["error", "warning", "pending"] as const).find(has);
  if (first !== undefined) return first;
  return rows.some(isLeftUnjudged) ? "not_applicable" : has("ok") ? "ok" : null;
}

function Chevron({ d }: { d: string }): JSX.Element {
  return (
    <svg width="10" height="10" viewBox="0 0 24 24" aria-hidden="true" className="vsh-chevron">
      <path d={d} />
    </svg>
  );
}

interface SheetLinks {
  /** « Champ » : montrer ce champ dans la vue brute. */
  onField: (target: FieldTarget) => void;
  /** « Message » : sélectionner ce message (`seq`) dans le rapport. */
  onMessage: (seq: number) => void;
}

/** La fiche, lue par le `SheetProvider` de l'application s'il y en a un. */
export function VideoSheet(links: SheetLinks): JSX.Element {
  const state = useSheetState();
  useSheetShown();
  return state === null ? <OwnSheet {...links} /> : <SheetView state={state} {...links} />;
}

function OwnSheet(links: SheetLinks): JSX.Element {
  return <SheetView state={useVideoSheet()} {...links} />;
}

function SheetView({ state: s, onField, onMessage }: SheetLinks & { state: SheetState }): JSX.Element {
  const t = useT();
  const file = useApp((x) => x.session?.file ?? null);
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const size = useSheetSize(root);

  // Rien à montrer : la ligne demandée par une autre vue n'attend pas une autre vidéo.
  const store = useAppStore();
  const target = useApp((x) => x.sheetTarget);
  const nothing = s.session !== null && ((s.video === null && s.indexEnded) || (s.sequencesFinal && s.sequences?.length === 0));
  useEffect(() => {
    if (target !== null && nothing && store.getState().sheetTarget === target) store.setState({ sheetTarget: null });
  }, [target, nothing, store]);

  let body: JSX.Element;
  if (s.session === null || file === null) {
    body = <LoadingState />;
  } else if (s.video === null) {
    body = <NoVideo searching={!s.indexEnded} />;
  } else if (s.error !== null && s.latest === null) {
    body = <ViewError error={s.error} onRetry={s.retry} />;
  } else if (s.sequences !== null && s.sequences.length === 0) {
    body = s.sequencesFinal ? (
      <NoParameters
        key={`${s.session}:${s.video}`}
        session={s.session}
        video={s.video}
        codec={s.codec}
        sheet={null}
        sequence={null}
        indexComplete={s.indexComplete}
        onMessage={onMessage}
      />
    ) : (
      <LoadingState label={t("sheet-no-params-yet")} />
    );
  } else if (s.latest === null) {
    body = <LoadingState label={t("sheet-loading")} />;
  } else {
    body = <Body key={`${s.session}:${s.video}`} state={s} sheet={s.sheet} latest={s.latest} size={size} onField={onField} onMessage={onMessage} />;
  }
  return (
    <div className="vsh" data-size={size} data-testid="video-sheet" ref={setRoot}>
      {body}
    </div>
  );
}

/**
 * Fiche d'une vidéo, montée tant qu'elle est choisie : d'une séquence à l'autre, l'en-tête, les thèmes repliés et
 * le défilement restent. `sheet` : la séquence montrée, `null` tant qu'elle se lit ; `latest` : la dernière lue,
 * dont seuls valent le contrôle et les comptes, qui sont ceux de la vidéo.
 */
function Body({
  state,
  sheet,
  latest,
  size,
  onField,
  onMessage,
}: {
  state: SheetState;
  sheet: Sheet | null;
  latest: Sheet;
  size: SheetSize;
  onField: (target: FieldTarget) => void;
  onMessage: (seq: number) => void;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const failureText = useFailureText();
  const [closed, setClosed] = useState<ReadonlySet<SheetTheme>>(new Set());
  const [active, setActive] = useState<string | null>(null);
  const grid = useRef<HTMLDivElement>(null);
  const launchRef = useRef<HTMLButtonElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const scrolled = useRef(0);
  const loading = sheet === null;
  useLayoutEffect(() => {
    if (!loading && scroller.current !== null) scroller.current.scrollTop = scrolled.current;
  }, [loading]);

  const settings = useApp((x) => x.settings);
  const allRows = sheet?.rows ?? [];
  const sizeRow = allRows.find((r) => r.value.type === "size");
  const format: SheetFormat = {
    t,
    msg,
    l,
    codec: latest.codec,
    measuring: isExpected(latest, settings),
    oneField: sizeRow?.value.type === "size" && sizeRow.value.one_field,
  };
  const themes = (Object.keys(THEMES) as SheetTheme[])
    .map((theme) => ({ theme, rows: allRows.filter((r) => r.theme === theme) }))
    .filter((g) => g.rows.length > 0);
  const visible = themes.filter((g) => !closed.has(g.theme)).flatMap((g) => g.rows);
  const tabStop = visible.find((r) => r.fact === active)?.fact ?? visible[0]?.fact ?? null;

  // Ligne demandée par une autre vue (Données) : son thème déplié, puis le focus.
  const store = useAppStore();
  const target = useApp((x) => x.sheetTarget);
  const [seenTarget, setSeenTarget] = useState<number | null>(null);
  if (sheet !== null && target !== null && target.nonce !== seenTarget) {
    setSeenTarget(target.nonce);
    const asked = sheet.rows.find((r) => r.fact === target.fact);
    if (asked !== undefined) {
      setActive(asked.fact);
      if (closed.has(asked.theme)) setClosed(new Set([...closed].filter((x) => x !== asked.theme)));
    }
  }
  useEffect(() => {
    if (target === null || loading) return;
    // Sans ligne demandée, pas de focus : son infobulle couvrirait la fiche.
    if (target.fact !== null) grid.current?.querySelector<HTMLElement>('.vsh-row[tabindex="0"]')?.focus();
    if (store.getState().sheetTarget === target) store.setState({ sheetTarget: null });
  }, [target, store, loading]);

  const step = (e: KeyboardEvent<HTMLElement>): void => {
    if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
    const rows = [...(grid.current?.querySelectorAll<HTMLElement>(".vsh-row") ?? [])];
    const at = rows.indexOf(document.activeElement as HTMLElement);
    if (at < 0) return;
    e.preventDefault();
    e.stopPropagation();
    rows[at + (e.key === "ArrowDown" ? 1 : -1)]?.focus();
  };

  // Lignes en faute par un message de la famille Syntaxe, que le résumé ne compte pas.
  const uncounted = sheet !== null && uncountedFault(sheet) !== null;
  const notes: { id: string; text: string }[] = [];
  if (sheet?.facts === "partial") notes.push({ id: "partial", text: t("sheet-note-partial") });
  if (sheet?.facts === "doubtful") notes.push({ id: "doubtful", text: t("sheet-note-doubtful") });
  if (state.before) notes.push({ id: "before", text: t("sheet-note-before") });
  if (state.beyond) notes.push({ id: "beyond", text: t("sheet-note-beyond") });
  if (uncounted) notes.push({ id: "syntax", text: t("sheet-note-syntax") });
  if (state.error !== null) notes.push({ id: "reread", text: t("sheet-note-reread", { reason: failureText(state.error).message }) });

  return (
    <>
      <SheetHead state={state} sheet={sheet} latest={latest} format={format} size={size} />
      <SheetBanner sheet={latest} indexEnded={state.indexEnded} launchRef={launchRef} />
      {sheet === null ? (
        state.error !== null ? (
          <ViewError error={state.error} onRetry={state.retry} />
        ) : (
          <LoadingState label={t("sheet-loading")} />
        )
      ) : sheet.facts === "unread" && state.session !== null ? (
        <NoParameters
          key={sheet.sequence}
          session={state.session}
          video={sheet.video}
          codec={sheet.codec}
          sheet={sheet}
          sequence={state.sequence}
          indexComplete={state.indexComplete}
          onMessage={onMessage}
        />
      ) : (
        <>
          {notes.map((x) => (
            <p key={x.id} className="vsh-note" role="note" data-testid={`sheet-note-${x.id}`}>
              <Led state={INFO_NOTES.has(x.id) ? "info" : "warn"} size={11} label={t(LED_LABEL_IDS[INFO_NOTES.has(x.id) ? "info" : "warn"])} />
              <span>{x.text}</span>
            </p>
          ))}
          <div role="grid" aria-label={t("sheet-title")} aria-readonly="true" className="vsh-grid" data-testid="sheet-body" ref={grid} onKeyDown={step}>
            <div role="row" className="vsh-cols">
              <Tooltip content={t("sheet-col-label-tip")}>
                <span role="columnheader" className="vsh-label">
                  {t("sheet-col-label")}
                </span>
              </Tooltip>
              <Tooltip content={t("sheet-col-value-tip")}>
                <span role="columnheader" className="vsh-value">
                  {t("sheet-col-value")}
                </span>
              </Tooltip>
              {size === "wide" && (
                <Tooltip content={t("sheet-col-raw-tip")}>
                  <span role="columnheader" className="vsh-raw">
                    {t("sheet-col-raw")}
                  </span>
                </Tooltip>
              )}
              <Tooltip content={t("sheet-col-verdict-tip")}>
                <span role="columnheader" className="vsh-verdict">
                  {size === "narrow" ? "" : t("sheet-col-verdict")}
                </span>
              </Tooltip>
              <Tooltip content={t("sheet-col-actions-tip")}>
                <span role="columnheader" className="vsh-actions">
                  {size === "narrow" ? "" : t("sheet-col-actions")}
                </span>
              </Tooltip>
            </div>
            <div
              className="vsh-scroll"
              role="presentation"
              ref={scroller}
              onScroll={(e) => {
                scrolled.current = e.currentTarget.scrollTop;
              }}
            >
              {themes.map(({ theme, rows }) => {
                const open = !closed.has(theme);
                const worst = themeVerdict(rows);
                const left = rows.filter(isLeftUnjudged).length;
                const count = (v: Verdict): number => rows.filter((r) => r.verdict === v).length;
                const toggle = (): void =>
                  setClosed((c) => {
                    const next = new Set(c);
                    if (!next.delete(theme)) next.add(theme);
                    return next;
                  });
                return (
                  <div key={theme} role="rowgroup" aria-label={t(THEMES[theme])}>
                    <div role="row">
                      <div role="gridcell">
                        <Tooltip content={t("sheet-fold-tip")}>
                          <button type="button" className="vsh-theme" data-testid="sheet-theme" aria-expanded={open} onClick={toggle}>
                            <Chevron d="M9 6l6 6-6 6" />
                            <span className="vsh-theme-name">{t(THEMES[theme])}</span>
                            {worst !== null && <VerdictMark verdict={worst} size={11} />}
                            <span className="vsh-theme-sum">
                              {[
                                t("sheet-rows", { n: rows.length }),
                                ...(count("error") > 0 ? [t("sheet-rows-error", { n: count("error") })] : []),
                                ...(count("warning") > 0 ? [t("sheet-rows-warning", { n: count("warning") })] : []),
                                ...(count("pending") > 0 ? [t("sheet-rows-pending", { n: count("pending") })] : []),
                                ...(left > 0 ? [t("sheet-rows-unjudged", { n: left })] : []),
                              ].join(" · ")}
                            </span>
                          </button>
                        </Tooltip>
                      </div>
                    </div>
                    {open &&
                      rows.map((r) => (
                        <SheetRow
                          key={r.fact}
                          row={r}
                          sheet={sheet}
                          format={format}
                          size={size}
                          tabStop={r.fact === tabStop}
                          onFocus={() => setActive(r.fact)}
                          onField={onField}
                          onMessage={onMessage}
                          onShowLaunch={() => launchRef.current?.focus()}
                        />
                      ))}
                  </div>
                );
              })}
            </div>
          </div>
          <div className="vsh-foot">
            {VERDICTS.map((v) => (
              <span key={v} className="vsh-legend">
                <VerdictMark verdict={v} size={10} />
                {t(VERDICT_LABELS[v])}
              </span>
            ))}
            <span className="vsh-spacer" />
            <span className="vsh-foot-keys">{t("sheet-foot")}</span>
          </div>
        </>
      )}
    </>
  );
}

/** En-tête : vidéo, séquence et ‹ ›, règles DVB, résumé. */
function SheetHead({
  state,
  sheet,
  latest,
  format,
  size,
}: {
  state: SheetState;
  sheet: Sheet | null;
  latest: Sheet;
  format: SheetFormat;
  size: SheetSize;
}): JSX.Element {
  const t = useT();
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const { l } = format;
  const n = (v: number): string => formatInt(v, l);
  const file = useApp((s) => s.session?.file ?? null);
  const ts = file?.root.type === "transport_stream";
  const videos = file?.videos ?? [];
  const nameOf = (video: number): string => (ts ? pidHex(video) : file?.root.type === "bmff" ? t("sheet-track", { n: video }) : "");
  const jump = useSessionAction(state.session);

  const rows = sheet?.rows ?? [];
  const of = (fact: string): string | null => {
    const r = rows.find((x) => x.fact === fact && x.value.type !== "absent");
    return r === undefined ? null : r.value.type === "size" ? `${r.value.width} × ${r.value.height}` : valueText(r, format);
  };
  const profile = of("profile");
  const profileRow = rows.find((x) => x.fact === "profile" && x.value.type !== "absent");
  const aboutIsName = profileRow === undefined || isNameOnly(profileRow, format);
  const about = [[CODEC_SHORT_NAMES[latest.codec], profile].filter((x) => x !== null).join(" "), of("size")].filter((x) => x !== null).join(" · ");

  const sequences = state.sequences ?? [];
  const at = sequences.findIndex((x) => x.index === state.sequence?.index);
  const go = (i: number): void => {
    const target = sequences[i];
    if (target === undefined) return;
    jump.run((session) => goToDecode(client, store, session, target.first).catch((e: unknown) => Promise.reject(asFailure(e))));
  };
  // `aria-disabled` : un bouton désactivé pendant le saut perdrait le focus du clavier.
  const canStep = (i: number): boolean => at >= 0 && i >= 0 && i < sequences.length && jump.state !== "sent";
  const jumpError = jump.state !== null && jump.state !== "sent" ? failureText(jump.state).message : null;

  const dvb = useApp((s) => isDvbOn(latest, s.settings));
  const pending = rows.filter((r) => r.verdict === "pending").length;
  const noCounts = noCountsId(latest);
  const gaps = gapsText(gapsOf(latest), t);
  // Vue étroite : dite dans l'infobulle, pour garder l'en-tête sur une ligne.
  const range = state.sequence === null ? null : t("sheet-sequence-range", { first: n(state.sequence.first), last: n(state.sequence.last) });
  return (
    <div className="vsh-head" role="toolbar" aria-label={t("sheet-head")}>
      {videos.length > 1 ? (
        <Tooltip content={t("sheet-video-tip")}>
          <select
            className="vsh-select"
            aria-label={t("sheet-video")}
            value={latest.video}
            onChange={(e) => {
              const video = Number(e.target.value);
              store.getState().selectStream(ts ? video : null, video);
            }}
          >
            {videos.map((v) => (
              <option key={v.video} value={v.video}>
                {[nameOf(v.video), v.video === latest.video ? about : CODEC_SHORT_NAMES[v.codec]].filter((x) => x !== "").join(" ")}
              </option>
            ))}
          </select>
        </Tooltip>
      ) : (
        <span className="vsh-video">
          {nameOf(latest.video) !== "" && <span className="vsh-pid mono">{nameOf(latest.video)}</span>}
          <span className="vsh-about" {...(aboutIsName ? { translate: "no" as const } : {})}>{about}</span>
        </span>
      )}
      <div className="vsh-seq" role="group" aria-label={t("sheet-sequence")}>
        <Tooltip content={t("sheet-sequence-previous")}>
          <button type="button" className="vsh-step" aria-label={t("sheet-sequence-previous")} aria-disabled={!canStep(at - 1)} onClick={() => canStep(at - 1) && go(at - 1)}>
            <Chevron d="M15 6l-6 6 6 6" />
          </button>
        </Tooltip>
        <Tooltip content={[...(range === null || size === "wide" ? [] : [range]), t(state.truncated ? "sheet-sequence-truncated-tip" : "sheet-sequence-tip")].join("\n")}>
          <span data-testid="sheet-sequence" className="vsh-seq-text">
            <span className="vsh-dim">{t("sheet-sequence")}</span>{" "}
            <span className="mono vsh-strong">{`${n(at + 1)} / ${n(sequences.length)}${state.truncated ? " +" : ""}`}</span>
            {range !== null && size === "wide" && <span className="vsh-range mono">{range}</span>}
          </span>
        </Tooltip>
        <Tooltip content={t("sheet-sequence-next")}>
          <button type="button" className="vsh-step" aria-label={t("sheet-sequence-next")} aria-disabled={!canStep(at + 1)} onClick={() => canStep(at + 1) && go(at + 1)}>
            <Chevron d="M9 6l6 6-6 6" />
          </button>
        </Tooltip>
      </div>
      {jumpError !== null && (
        <span className="vsh-banner-error" role="alert">
          {jumpError}
        </span>
      )}
      <span className="vsh-spacer" />
      {ts && latest.rows.length > 0 && (
        <Tooltip content={t("sheet-dvb-tip")}>
          <span className="vsh-chip" data-testid="sheet-dvb">
            {t(dvb ? "sheet-dvb-on" : "sheet-dvb-off")}
          </span>
        </Tooltip>
      )}
      <Tooltip content={t("sheet-summary-tip")}>
        <div className="vsh-summary" role="group" aria-label={t("sheet-summary")} data-testid="sheet-summary">
          {noCounts !== null ? (
            <span className="vsh-count">{t(noCounts)}</span>
          ) : (
            <>
              <span className="vsh-count" data-on={latest.errors > 0 ? "error" : undefined}>
                <Led state="err" size={11} label={t(LED_LABEL_IDS.err)} />
                <span className="mono vsh-strong">{n(latest.errors)}</span>
                <span>{t("sheet-errors", { n: latest.errors })}</span>
              </span>
              <span className="vsh-count" data-on={latest.warnings > 0 ? "warning" : undefined}>
                <Led state="warn" size={11} label={t(LED_LABEL_IDS.warn)} />
                <span className="mono vsh-strong">{n(latest.warnings)}</span>
                <span>{t("sheet-warnings", { n: latest.warnings })}</span>
              </span>
            </>
          )}
          {gaps !== null && (
            <span className="vsh-count">
              <Led state="info" size={11} label={t(LED_LABEL_IDS.info)} />
              <span>{gaps}</span>
            </span>
          )}
          {Object.entries(EDGE_TEXTS)
            .filter(([why]) => latest.unjudged?.some((u) => u.why === why) === true)
            .map(([why, id]) => (
              <span key={why} className="vsh-count">
                <span>{t(id)}</span>
              </span>
            ))}
          {pending > 0 && (
            <span className="vsh-count">
              <VerdictMark verdict="pending" size={11} />
              <span className="mono vsh-strong">{n(pending)}</span>
              <span>{t("sheet-verdict-pending")}</span>
            </span>
          )}
        </div>
      </Tooltip>
    </div>
  );
}
