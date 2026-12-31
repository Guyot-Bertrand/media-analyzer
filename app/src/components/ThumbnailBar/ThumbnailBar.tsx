// Barre de vignettes (Thumbnails.dc.html) : boutons de navigation (début, I précédente, précédente ;
// suivante, I suivante, fin), 7 à 11 vignettes autour de l'image courante (badge de type, index de
// décodage et de présentation, unités de paramètres, image non décodable, LED des messages),
// « Aller à », modes toutes / RAP / I, barre de position (repères des messages, partie non indexée
// hachurée). Raccourcis : ←/→, Ctrl+←/→, Début/Fin, Ctrl+G, F8 / Maj+F8 (NAV.KEY.01). La molette
// fait défiler la fenêtre sans changer d'image (NAV.THUMB.04, `useWindowScroll`).
//
// Variante OTT (UI.SEG.MARKS.01) : marques du moteur (`ott_marks`) sur la barre de position ; un
// losange mène à l'image de son premier événement et le montre dans Segments › Événements ; une
// limite de segment mène à la 1re image du segment qui y commence.
//
// Les cibles des boutons viennent du moteur (`nav_targets`) ; l'image courante est celle du store
// (UI.SYNC.01). Les vignettes sont demandées par `request_thumbnails` (`useThumbnailRequests`), qui
// remplace l'ensemble précédent (jamais par `request_frame`, réservé à la vue), 150 ms après que la
// vue a peint l'image de la dernière navigation, et dessinées par un seul contexte WebGL2 partagé (`createSharedRenderer`),
// recopié dans le canevas 2D de chaque vignette. Le focus dans la liste : `useThumbFocus`.
import type { FrameItem, NavMode, NavTarget, ReportRow } from "@contract";
import { useEffect, useMemo, useRef, useState, type JSX, type KeyboardEvent, type RefObject } from "react";
import { asFailure } from "../../api/errors";
import { errorOf, useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useShortcuts, type Shortcut } from "../../hooks/useShortcuts";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { beginNavigation, goToFrame } from "../../store/goto";
import { publishedOf } from "../../store/app";
import { useApp, useAppStore, useClient } from "../../store/context";
import { createSharedRenderer, type ContextEvents, type SharedRenderer } from "../../video/gl";
import { NARROW_WIDTH } from "../AppShell/layout";
import { useFailureText } from "../EmptyState/EmptyState";
import { INIT_SHORTCUT } from "../FragmentInitPrompt/FragmentInitPrompt";
import { GotoField } from "../GotoField/GotoField";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { PositionBar } from "../PositionBar/PositionBar";
import { MARK_BUCKETS, markerBuckets, markerLabels } from "../PositionBar/position";
import { goToEvent, goToSegment, showEvent } from "../SegmentsView/format";
import { useOttVersion } from "../SegmentsView/paged";
import { Tooltip } from "../Tooltip/Tooltip";
import { MAX_ISSUES, issuesByFrame, nextIssue, useIssues } from "./issues";
import { BUTTON_KEYS, GOTO_SHORTCUT, ICONS, NEXT_ISSUE_SHORTCUT, PREV_ISSUE_SHORTCUT, NavButton, type ButtonId } from "./NavButton";
import { useHeldKeys, useNavTargets, useWidth, useWindowStart } from "./navHooks";
import { ThumbCard } from "./ThumbCard";
import { imageHeight, thumbnailCount } from "./thumbnails";
import { useThumbFocus } from "./useThumbFocus";
import { useThumbnailRequests } from "./useThumbnailRequests";
import { useWindowScroll } from "./useWindowScroll";
import "./ThumbnailBar.css";

/** Actions de navigation offertes à la barre d'outils de la coque. */
export interface NavActions {
  focusGoto(): void;
  nextIssue(): void;
  prevIssue(): void;
}

const MODES: readonly NavMode[] = ["all", "rap", "intra"];

export function ThumbnailBar({
  createRenderer = createSharedRenderer,
  actionsRef,
  ott = false,
  onDesignateInit,
}: {
  /** Rendu partagé des vignettes (simulé par les tests de composant). */
  createRenderer?: (events: ContextEvents) => SharedRenderer;
  /** Actions offertes à la barre d'outils de la coque (« Aller à », erreur suivante, précédente). */
  actionsRef?: RefObject<NavActions | null>;
  /** Variante OTT analysée : marques des segments et des événements sur la barre de position. */
  ott?: boolean;
  /**
   * Fragment ouvert seul sans segment d'initialisation (M8b, `Thumbnails.dc.html`) : aucune
   * vignette, l'état le dit et son bouton ouvre le choix du segment.
   */
  onDesignateInit?: () => void;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const n = (v: number): string => formatInt(v, locale === "en" ? "en" : "fr");
  const failureText = useFailureText();
  const client = useClient();
  const store = useAppStore();
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const file = useApp((s) => s.session?.file ?? null);
  const current = useApp((s) => s.current);
  const index = useApp((s) => s.index);
  const counts = useApp((s) => s.reportCounts);
  const video = current?.video ?? null;
  const presIdx = current?.presIdx ?? null;
  const publishedList = useApp((s) => s.published);
  const published = publishedOf(publishedList, video) ?? 0;
  const session = ready ? sessionId : null;

  const rootRef = useRef<HTMLDivElement>(null);
  const width = useWidth(rootRef);
  const count = thumbnailCount(width);
  const imgH = imageHeight(width);
  const [mode, setMode] = useState<NavMode>("all");
  const [notice, setNotice] = useState<string | null>(null);
  const gotoRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  // Navigation : image de la piste courante (autre piste : sélection du flux, puis l'image).
  const go = (pres: number, toVideo?: number): void => {
    setNotice(null);
    const s = store.getState();
    const v = toVideo ?? s.current?.video;
    if (v === undefined) return;
    goToFrame(s, pres, v);
  };
  const goTarget = (target: NavTarget | undefined): void => {
    if (target?.type === "frame") go(target.pres_idx);
  };

  // Cibles des boutons et fenêtre de vignettes.
  const { targets, failed: targetsFailed } = useNavTargets(session, video, mode, presIdx);
  const keys = useHeldKeys(store, session, mode, targets, targetsFailed, go);
  const centred = useWindowStart(session, video, mode, presIdx, count, published);
  const scroll = useWindowScroll({
    rootRef,
    listRef,
    session,
    video,
    mode,
    presIdx,
    navToken: current,
    count,
    published,
    base: centred,
  });
  const start = scroll.start;
  const windowReq =
    session !== null && video !== null && start !== null && width > 0
      ? { session, video, mode, pres_idx: start, count }
      : null;
  const shortWindow = useRef(false);
  const win = useEngineQuery("frames_window", windowReq, {
    // Fenêtre incomplète pendant l'indexation : relue quand des images sont publiées.
    refreshOn: (e) => e.type === "index_progress" && shortWindow.current,
  });
  const winValue = win.status === "ready" ? win.value : win.status === "idle" ? null : win.previous;
  // Nouvelle fenêtre en lecture (pas un simple rafraîchissement de la même) : les images montrées
  // sont encore celles de la fenêtre d'avant.
  const windowKey = windowReq === null ? null : JSON.stringify(windowReq);
  const [readFor, setReadFor] = useState<string | null>(windowKey);
  if (win.status !== "loading" && readFor !== windowKey) setReadFor(windowKey);
  const newWindow = win.status === "loading" && readFor !== windowKey;
  const items: FrameItem[] = winValue !== null && winValue.video === video && winValue.mode === mode ? winValue.items : [];
  useEffect(() => {
    shortWindow.current = items.length < count;
  });

  // Vignettes : un ensemble par fenêtre, demandé au repos de la navigation.
  const thumbs = useThumbnailRequests({
    createRenderer,
    session,
    video,
    items,
    imgH,
    newWindow,
    navToken: current,
    presIdx,
    notch: scroll.notch,
  });

  // Messages d'erreur et d'avertissement : repères, LED des vignettes, F8 / Maj+F8.
  const issues = useIssues(session, counts);
  const onFrame = useMemo(() => (video === null ? new Map<number, "error" | "warning">() : issuesByFrame(issues.rows, video)), [issues.rows, video]);
  // F8 en cours : message visé et validité de la navigation. Un second F8 distinct part de ce
  // message (pas de l'image courante, pas encore changée) ; sa propre navigation remplace la
  // première (dernière action gagne), qui est abandonnée à son arrivée.
  const issueMove = useRef<{ row: ReportRow; holds: () => boolean } | null>(null);
  const goToMessage = (seq: number): (() => boolean) | null => {
    if (session === null) return null;
    const holds = beginNavigation(store);
    client.query("report_target", { session, seq }).then(
      (ref) => {
        if (!holds()) return;
        if (ref !== null && ref.pres_idx !== null) go(ref.pres_idx, ref.video);
        else {
          issueMove.current = null;
          setNotice(t("nav-message-no-frame"));
        }
      },
      (e: unknown) => {
        if (!holds()) return;
        issueMove.current = null;
        const f = asFailure(e);
        setNotice(failureText(f).message);
      },
    );
    return holds;
  };
  const stepIssue = (dir: 1 | -1, repeat = false): void => {
    if (video === null || presIdx === null) return;
    const moving = issueMove.current !== null && issueMove.current.holds() ? issueMove.current.row : null;
    // Répétition automatique pendant une navigation F8 en cours : ignorée.
    if (repeat && moving !== null) return;
    const from = moving?.frame ?? null;
    const row = from === null || from.pres_idx === null ? nextIssue(issues.rows, video, presIdx, dir) : nextIssue(issues.rows, from.video, from.pres_idx, dir);
    // Rien trouvé : « aucune erreur » seulement si la liste est entière et à jour.
    if (row === null && issues.error !== null) setNotice(t("nav-issues-unavailable", { reason: failureText(issues.error).message }));
    else if (row === null && issues.pending) setNotice(t("nav-issues-reading"));
    else if (row === null && issues.truncated) setNotice(t("nav-issues-truncated", { n: n(MAX_ISSUES) }));
    else if (row === null) setNotice(t(dir === 1 ? "nav-no-next-issue" : "nav-no-prev-issue"));
    else {
      const holds = goToMessage(row.seq);
      issueMove.current = holds === null ? null : { row, holds };
    }
  };
  const focusGoto = (): void => {
    gotoRef.current?.focus();
    gotoRef.current?.select();
  };
  const navOn = session !== null && video !== null && presIdx !== null;
  useEffect(() => {
    if (actionsRef === undefined) return;
    actionsRef.current = navOn
      ? { focusGoto, nextIssue: () => stepIssue(1), prevIssue: () => stepIssue(-1) }
      : null;
  });

  // Raccourcis : flèches laissées à un curseur (transparence de la vue) qui a le focus.
  const arrowsFree = (): boolean =>
    navOn && !(document.activeElement instanceof HTMLInputElement && document.activeElement.type === "range");
  const shortcuts: Shortcut[] = [
    ...(Object.keys(BUTTON_KEYS) as ButtonId[]).map((id) => ({
      keys: BUTTON_KEYS[id].keys,
      run: (e: { repeat: boolean }) => keys.press(id, e.repeat),
      enabled: arrowsFree,
    })),
    { keys: GOTO_SHORTCUT, run: focusGoto, enabled: () => navOn },
    { keys: NEXT_ISSUE_SHORTCUT, run: (e: { repeat: boolean }) => stepIssue(1, e.repeat), enabled: () => navOn },
    { keys: PREV_ISSUE_SHORTCUT, run: (e: { repeat: boolean }) => stepIssue(-1, e.repeat), enabled: () => navOn },
  ];
  useShortcuts(shortcuts);

  const navButton = (id: ButtonId): JSX.Element => (
    <NavButton key={id} id={id} target={targets?.[id]} enabled={navOn} onGo={goTarget} />
  );

  // Un seul arrêt de tabulation dans la liste : la vignette courante (sinon la première).
  const tabStop = items.some((i) => i.pres_idx === presIdx) ? presIdx : (items[0]?.pres_idx ?? null);
  const card = (i: FrameItem): JSX.Element => {
    const ticket = thumbs.tickets?.get(i.pres_idx);
    return (
      <ThumbCard
        key={i.pres_idx}
        item={i}
        isCurrent={i.pres_idx === presIdx}
        tabStop={i.pres_idx === tabStop}
        imgH={imgH}
        result={ticket === undefined || session === null ? undefined : thumbs.results.get(`${session}:${ticket}`)}
        refused={ticket === undefined ? thumbs.refused : null}
        rendererFailed={thumbs.rendererFailed}
        issue={onFrame.get(i.pres_idx)}
        draw={thumbs.draw}
        restorations={thumbs.restorations}
        n={n}
        onSelect={() => go(i.pres_idx)}
      />
    );
  };

  const focus = useThumbFocus(listRef, presIdx, items.map((i) => i.pres_idx).join(","), tabStop);

  const onModeKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const dir = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (dir === 0) return;
    e.preventDefault();
    const next = MODES[(MODES.indexOf(mode) + dir + MODES.length) % MODES.length] ?? "all";
    setMode(next);
    e.currentTarget.querySelector<HTMLElement>(`[data-mode="${next}"]`)?.focus();
  };

  // Barre de position : partie indexée, image courante, repères des messages.
  const indexedFraction =
    index === null ? 0 : index.complete ? 1 : index.bytes_total > 0 ? index.bytes_done / index.bytes_total : 0;
  const size = index?.bytes_total ?? file?.size ?? 0;
  const markers = useMemo(() => markerBuckets(issues.rows, size), [issues.rows, size]);
  // Textes des repères : traduits une fois par repère, pas à chaque image (rien n'en dépend).
  const markerTexts = useMemo(
    () =>
      markerLabels(markers, issues.rows, (row, count) => {
        const text = msg(row.description);
        return count > 1 ? t("bar-marker-more", { message: text, more: count - 1 }) : text;
      }),
    [markers, issues.rows, msg, t],
  );
  const markersNote =
    issues.error !== null
      ? t("bar-markers-failed", { reason: failureText(issues.error).message })
      : issues.truncated
        ? t("bar-markers-truncated", { n: n(MAX_ISSUES) })
        : null;
  // Curseur à l'octet de l'image courante (échelle des repères) : lu dans la fenêtre, et gardé
  // quand la molette l'en fait sortir (l'image courante n'a pas changé).
  const curItem = items.find((i) => i.pres_idx === presIdx);
  const curKey = `${session}:${video}:${presIdx}`;
  const [curOffset, setCurOffset] = useState<{ key: string; offset: number } | null>(null);
  if (curItem !== undefined && (curOffset?.key !== curKey || curOffset.offset !== curItem.offset)) {
    setCurOffset({ key: curKey, offset: curItem.offset });
  }
  const knownOffset = curItem?.offset ?? (curOffset?.key === curKey ? curOffset.offset : undefined);
  const cursorFraction = knownOffset !== undefined && size > 0 ? Math.min(1, knownOffset / size) : null;

  // Marques OTT : relues quand les données de la variante changent (structure, compteurs, fin de
  // l'indexation), jamais au fil de l'avancement.
  const ottVersion = useOttVersion();
  const marksQ = useEngineQuery("ott_marks", ott && session !== null ? { session, buckets: MARK_BUCKETS } : null, {
    version: ottVersion,
  });
  const ottMarks = ott ? valueOf(marksQ) : null;
  const marksError = ott ? errorOf(marksQ) : null;
  const ottNote = marksError === null ? null : t("bar-ott-failed", { reason: failureText(marksError).message });
  /** Image d'une marque OTT (losange, limite), sinon ce qui l'empêche, dit sous la barre d'outils. */
  const goToMark = (go: (s: number) => Promise<boolean>): void => {
    if (session === null) return;
    setNotice(null);
    go(session).then(
      (found) => {
        if (!found) setNotice(t("seg-no-frame"));
      },
      (e: unknown) => setNotice(t("seg-go-failed", { reason: failureText(asFailure(e)).message })),
    );
  };
  const onEvent = (seq: number): void => {
    // L'événement dans la liste de Segments › Événements (par temps : rang demandé au moteur), et
    // son image (l'échec d'une lecture est dit par celle de l'image).
    if (session !== null) showEvent(client, store, session, seq).catch(() => undefined);
    goToMark((s) => goToEvent(client, store, s, seq));
  };
  const onSegment = (index: number): void => goToMark((s) => goToSegment(client, store, s, index));
  const winError = win.status === "error" ? failureText(win.error).message : null;
  // « Recentrer » : fenêtre défilée dont l'étendue ne couvre plus l'image courante, du côté où
  // elle se trouve (dans les modes RAP et I, l'image courante peut être entre deux vignettes).
  const firstShown = items[0]?.pres_idx;
  const lastShown = items.at(-1)?.pres_idx;
  const recenterSide =
    scroll.offset === 0 || presIdx === null || firstShown === undefined || lastShown === undefined
      ? null
      : presIdx < firstShown ? "start" : presIdx > lastShown ? "end" : null;

  return (
    <div className={width < NARROW_WIDTH ? "thumbbar compact" : "thumbbar"} ref={rootRef} data-testid="thumbbar">
      <div className="thumbbar-row">
        <div role="group" aria-label={t("nav-back")} className="nav-group">
          {navButton("first")}
          {navButton("prev_intra")}
          {navButton("prev")}
        </div>
        <div className="thumbs-area">
          <div
            role="listbox"
            aria-label={t("thumbs-label")}
            className="thumbs"
            data-testid="thumbs"
            ref={listRef}
            onFocus={focus.onListFocus}
            onBlur={focus.onListBlur}
          >
            {items.map(card)}
            {winError !== null && items.length === 0 && (
              <div className="thumbs-error" role="alert">
                <Led state="err" size={14} label={t(LED_LABEL_IDS.err)} />
                <span>{winError}</span>
              </div>
            )}
          </div>
          {onDesignateInit !== undefined && (
            <div className="thumbs-noinit" role="status" data-testid="thumbs-noinit">
              <Led state="warn" size={16} label={t(LED_LABEL_IDS.warn)} />
              <span className="thumbs-noinit-text">
                <span className="thumbs-noinit-title">{t("frag-init-title")}</span>
                <span>{t("frag-init-thumbs-sub")}</span>
              </span>
              <Tooltip content={t("frag-init-designate-tip")} shortcut={INIT_SHORTCUT}>
                <button type="button" className="thumbs-noinit-button" onClick={onDesignateInit}>
                  {t("frag-init-designate")}
                </button>
              </Tooltip>
            </div>
          )}
          {recenterSide !== null && (
            <Tooltip content={t("thumb-recenter-tip")}>
              <button
                type="button"
                className={`thumb-recenter thumb-recenter-${recenterSide}`}
                data-testid="thumb-recenter"
                aria-label={t("thumb-recenter")}
                onClick={() => scroll.recenter()}
              >
                <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d={recenterSide === "start" ? ICONS.prev : ICONS.next} />
                </svg>
                {t("thumb-recenter")}
              </button>
            </Tooltip>
          )}
        </div>
        <div role="group" aria-label={t("nav-forward")} className="nav-group">
          {navButton("next")}
          {navButton("next_intra")}
          {navButton("last")}
        </div>
        <div className="thumbbar-side">
          <GotoField
            inputRef={gotoRef}
            session={session}
            video={video}
            presIdx={presIdx}
            onGo={(p) => go(p)}
            onNotice={setNotice}
          />
          <Tooltip content={t("nav-mode-tip")} hover={false}>
            <div role="radiogroup" aria-label={t("nav-mode")} className="nav-modes" onKeyDown={onModeKey}>
              {MODES.map((m) => (
                <Tooltip key={m} content={t(`nav-mode-${m}-tip`)}>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={mode === m}
                    tabIndex={mode === m ? 0 : -1}
                    data-mode={m}
                    className="nav-mode"
                    onClick={() => setMode(m)}
                  >
                    {t(`nav-mode-${m}`)}
                  </button>
                </Tooltip>
              ))}
            </div>
          </Tooltip>
          {notice !== null && (
            <div className="nav-notice" role="alert" data-testid="nav-notice">
              {notice}
            </div>
          )}
        </div>
      </div>
      <PositionBar
        indexedFraction={indexedFraction}
        indexing={index !== null && !index.complete}
        total={published}
        presIdx={presIdx}
        markers={markers}
        markerLabels={markerTexts}
        markersNote={markersNote === null ? ottNote : ottNote === null ? markersNote : `${markersNote}\n${ottNote}`}
        cursorFraction={cursorFraction}
        onFrame={(p) => go(p)}
        onMarker={goToMessage}
        ottMarks={ottMarks}
        onEvent={onEvent}
        onSegment={onSegment}
      />
    </div>
  );
}
