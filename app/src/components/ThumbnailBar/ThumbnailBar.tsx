// Barre de vignettes (Thumbnails.dc.html) : boutons de navigation (début, I précédente, précédente ;
// suivante, I suivante, fin), 7 à 11 vignettes autour de l'image courante (badge de type, index de
// décodage et de présentation, unités de paramètres, image non décodable, LED des messages),
// « Aller à », modes toutes / RAP / I, barre de position (repères des messages, partie non indexée
// hachurée). Raccourcis : ←/→, Ctrl+←/→, Début/Fin, Ctrl+G, F8 / Maj+F8 (NAV.KEY.01). La molette
// fait défiler la fenêtre sans changer d'image (NAV.THUMB.04, `useWindowScroll`).
//
// Les cibles des boutons viennent du moteur (`nav_targets`) ; l'image courante est celle du store
// (UI.SYNC.01). Les vignettes sont demandées par `request_thumbnails`, qui remplace l'ensemble
// précédent (jamais par `request_frame`, réservé à la vue), et dessinées par un seul contexte
// WebGL2 partagé (`createSharedRenderer`), recopié dans le canevas 2D de chaque vignette.
import type { FrameItem, NavMode, NavTarget, NavTargets, SessionId } from "@contract";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FocusEvent,
  type JSX,
  type KeyboardEvent,
  type RefObject,
} from "react";
import { EngineFailure, TransportFailure, asFailure } from "../../api/errors";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { useShortcuts, type Shortcut } from "../../hooks/useShortcuts";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { goToFrame } from "../../store/goto";
import { publishedOf } from "../../store/app";
import { useApp, useAppStore, useClient } from "../../store/context";
import { FrameFeed, type FrameResult } from "../../video/feed";
import { createSharedRenderer, type ContextEvents, type SharedRenderer } from "../../video/gl";
import { NARROW_WIDTH } from "../AppShell/layout";
import { useFailureText } from "../EmptyState/EmptyState";
import { GotoField } from "../GotoField/GotoField";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { PositionBar } from "../PositionBar/PositionBar";
import { markerBuckets } from "../PositionBar/position";
import { Tooltip } from "../Tooltip/Tooltip";
import { MAX_ISSUES, issuesByFrame, nextIssue, useIssues } from "./issues";
import { imageHeight, paramTags, thumbnailCount, thumbnailOut, windowStart } from "./thumbnails";
import { useSettled, useWindowScroll } from "./useWindowScroll";
import "./ThumbnailBar.css";

/** Actions de navigation offertes à la barre d'outils de la coque. */
export interface NavActions {
  focusGoto(): void;
  nextIssue(): void;
  prevIssue(): void;
}

type ButtonId = "first" | "prev_intra" | "prev" | "next" | "next_intra" | "last";

/** Raccourci de chaque bouton (notation de `useShortcuts`) et sa notation affichée. */
const BUTTON_KEYS: Record<ButtonId, { keys: string; label: string }> = {
  first: { keys: "Home", label: "key-home" },
  prev_intra: { keys: "Ctrl+ArrowLeft", label: "key-ctrl-left" },
  prev: { keys: "ArrowLeft", label: "key-left" },
  next: { keys: "ArrowRight", label: "key-right" },
  next_intra: { keys: "Ctrl+ArrowRight", label: "key-ctrl-right" },
  last: { keys: "End", label: "key-end" },
};

const ICONS: Record<ButtonId, string> = {
  first: "M6 5v14M18 6l-7 6 7 6",
  prev_intra: "M15 6l-6 6 6 6",
  prev: "M15 6l-6 6 6 6",
  next: "M9 6l6 6-6 6",
  next_intra: "M9 6l6 6-6 6",
  last: "M18 5v14M6 6l7 6-7 6",
};

const MODES: readonly NavMode[] = ["all", "rap", "intra"];

/** Options du rendu des vignettes : image entière, toutes les composantes. */
const THUMB_OPTIONS = { zoom: "fit", show: { y: true, u: true, v: true } } as const;

/** Issue d'une vignette : celle du moteur, ou l'échec du transport qui l'a empêchée. */
type ThumbResult = FrameResult | { type: "transport"; failure: TransportFailure };

/** Rapport largeur / hauteur supposé avant la première vignette rendue. */
const DEFAULT_ASPECT = 16 / 9;

/** Taille d'un élément, suivie. */
function useWidth(ref: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (el === null) return;
    const measure = (): void => setWidth(Math.floor(el.getBoundingClientRect().width));
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return width;
}

/**
 * Cibles des boutons depuis l'image `presIdx` (relues à chaque avancée de l'indexation, qui déplace
 * la dernière image) ; `null` tant qu'elles ne sont pas connues pour cette image.
 */
function useNavTargets(
  session: SessionId | null,
  video: number | null,
  mode: NavMode,
  presIdx: number | null,
): NavTargets | null {
  const client = useClient();
  const [tick, setTick] = useState(0);
  const [got, setGot] = useState<{ key: string; targets: NavTargets } | null>(null);
  useEffect(() => client.onEvent((e) => e.type === "index_progress" && setTick((t) => t + 1)), [client]);
  const key = session === null || video === null || presIdx === null ? null : `${session}:${video}:${mode}:${presIdx}`;
  useEffect(() => {
    if (key === null || session === null || video === null || presIdx === null) return;
    let live = true;
    client.answer("nav_targets", { session, video, mode, pres_idx: presIdx }).then(
      (targets) => {
        if (live) setGot({ key, targets });
      },
      (e: unknown) => {
        // Cibles inconnues : les boutons restent inactifs (la vue dit l'échec de l'image).
        if (live && !(e instanceof EngineFailure || e instanceof TransportFailure)) console.error("nav_targets failed", e);
      },
    );
    return () => {
      live = false;
    };
  }, [client, key, session, video, mode, presIdx, tick]);
  return got !== null && got.key === key ? got.targets : null;
}

/**
 * Première image de la fenêtre : centrée sur l'image courante en mode « toutes » ; dans les autres
 * modes, `half` images du mode en arrière (`nav_targets`, cible `prev`).
 */
function useWindowStart(
  session: SessionId | null,
  video: number | null,
  mode: NavMode,
  presIdx: number | null,
  count: number,
  published: number,
): number | null {
  const client = useClient();
  const [walked, setWalked] = useState<{ key: string; scope: string; start: number } | null>(null);
  const half = Math.floor(count / 2);
  const scope = `${session}:${video}:${mode}`;
  const key =
    mode === "all" || session === null || video === null || presIdx === null ? null : `${scope}:${presIdx}:${half}`;
  useEffect(() => {
    if (key === null || session === null || video === null || presIdx === null) return;
    let live = true;
    void (async () => {
      let p = presIdx;
      for (let i = 0; i < half && live; i++) {
        const t = await client.answer("nav_targets", { session, video, mode, pres_idx: p });
        if (t.prev.type !== "frame") break;
        p = t.prev.pres_idx;
      }
      if (live) setWalked({ key, scope, start: p });
    })().catch(() => {
      // Marche impossible : la fenêtre part de l'image courante.
      if (live) setWalked({ key, scope, start: presIdx });
    });
    return () => {
      live = false;
    };
  }, [client, key, scope, session, video, mode, presIdx, half]);
  if (presIdx === null) return null;
  if (mode === "all") return windowStart(presIdx, count, published);
  // Pendant la marche, la fenêtre précédente du même mode reste affichée.
  if (walked === null || walked.scope !== scope) return null;
  return walked.start;
}

/** Image d'une vignette : canevas 2D recopié du rendu partagé. */
function ThumbImage({
  result,
  failed,
  draw,
  restorations,
}: {
  result: ThumbResult | undefined;
  /** Vignette impossible (demande refusée, rendu indisponible) : jamais « en cours ». */
  failed: boolean;
  draw: (canvas: HTMLCanvasElement, r: Extract<FrameResult, { type: "ready" }>) => boolean;
  restorations: number;
}): JSX.Element {
  const ref = useRef<HTMLCanvasElement>(null);
  const [drawn, setDrawn] = useState<ThumbResult | null>(null);
  useLayoutEffect(() => {
    const canvas = ref.current;
    if (canvas === null || failed || result?.type !== "ready") return;
    const ok = draw(canvas, result);
    // Contexte perdu : rien de dessiné, à refaire à sa restauration.
    queueMicrotask(() => setDrawn(ok ? result : null));
  }, [result, failed, draw, restorations]);
  const state = failed
    ? "failed"
    : result === undefined ? "loading" : result.type !== "ready" ? "failed" : drawn === result ? "ready" : "loading";
  return (
    <canvas
      ref={ref}
      className="thumb-canvas"
      data-state={state}
      aria-hidden="true"
      hidden={state !== "ready"}
    />
  );
}

export function ThumbnailBar({
  createRenderer = createSharedRenderer,
  actionsRef,
}: {
  /** Rendu partagé des vignettes (simulé par les tests de composant). */
  createRenderer?: (events: ContextEvents) => SharedRenderer;
  /** Actions offertes à la barre d'outils de la coque (« Aller à », erreur suivante, précédente). */
  actionsRef?: RefObject<NavActions | null>;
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
  const targets = useNavTargets(session, video, mode, presIdx);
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

  // Vignettes : un ensemble par fenêtre (images décodables), à la taille de l'image de la vignette.
  const owner = session === null || video === null ? null : `${session}:${video}`;
  const [aspect, setAspect] = useState<{ owner: string; value: number } | null>(null);
  const out = thumbnailOut(imgH, aspect !== null && aspect.owner === owner ? aspect.value : DEFAULT_ASPECT);
  const wanted = items.filter((i) => i.decodable).map((i) => i.pres_idx);
  const thumbsReq =
    session === null || video === null || wanted.length === 0
      ? null
      : { session, video, pres_idx: wanted, out_width: out.width, out_height: out.height };
  const thumbsKey = thumbsReq === null ? null : JSON.stringify(thumbsReq);
  // Après la molette, l'ensemble n'est demandé que 150 ms après le dernier cran : un ensemble
  // lointain déplacerait la session de décodage unique (docs/05). Pendant la lecture d'une
  // nouvelle fenêtre, celle d'avant (déjà demandée, ou défilée et jamais demandée) ne l'est pas.
  const applied = useSettled(thumbsKey, thumbsReq, scroll.wheeled, newWindow);
  const appliedKey = applied?.key ?? null;
  const [tickets, setTickets] = useState<{ key: string; byPres: Map<number, number> } | null>(null);
  const [thumbsFailed, setThumbsFailed] = useState<{ key: string; error: EngineFailure | TransportFailure } | null>(null);
  useEffect(() => {
    if (applied === null || applied.req === null) return;
    let live = true;
    const { key, req } = applied;
    const pres = req.pres_idx;
    client
      .answer("request_thumbnails", req)
      .then(
        (th) => {
          if (!live) return;
          const byPres = new Map<number, number>();
          th.tickets.forEach((ticket, i) => {
            const p = pres[i];
            if (p !== undefined) byPres.set(p, ticket);
          });
          setTickets({ key, byPres });
        },
        (e: unknown) => {
          // Vignettes refusées : chaque carte voulue dit la raison (index et type restent affichés).
          if (!live) return;
          const error =
            asFailure(e);
          setThumbsFailed({ key, error });
        },
      );
    return () => {
      live = false;
    };
  }, [client, applied]);

  // Issues des tickets de l'ensemble courant (un ticket gardé d'un ensemble à l'autre n'est lu qu'une fois).
  const feed = useMemo(() => new FrameFeed(client), [client]);
  useEffect(() => feed.attach(), [feed]);
  const [results, setResults] = useState<Map<string, ThumbResult>>(() => new Map());
  const asked = useRef(new Set<string>());
  // Issue reçue : gardée avec celles des tickets encore demandés (l'ensemble courant).
  const settle = (k: string, r: ThumbResult): void =>
    setResults((m) => {
      const next = new Map([...m].filter(([key]) => asked.current.has(key)));
      return next.set(k, r);
    });
  // Pendant l'attente après la molette, l'ensemble appliqué reste lu : ses images restent affichées.
  const currentTickets = tickets !== null && tickets.key === appliedKey ? tickets.byPres : null;
  useEffect(() => {
    if (currentTickets === null || session === null) return;
    const keep = new Set([...currentTickets.values()].map((tk) => `${session}:${tk}`));
    for (const k of [...asked.current]) if (!keep.has(k)) asked.current.delete(k);
    for (const ticket of currentTickets.values()) {
      const k = `${session}:${ticket}`;
      if (asked.current.has(k)) continue;
      asked.current.add(k);
      feed.fetch(session, ticket).then(
        (r) => {
          if (!asked.current.has(k)) return;
          settle(k, r);
          if (r.type === "ready" && owner !== null) {
            const d = r.planes.descriptor;
            const a = d.full_width / d.full_height;
            setAspect((prev) =>
              prev !== null && prev.owner === owner && Math.abs(prev.value - a) < 0.01 ? prev : { owner, value: a },
            );
          }
        },
        (e: unknown) => {
          if (!asked.current.has(k)) return;
          const r: ThumbResult =
            e instanceof EngineFailure
              ? { type: "failed", error: e.error }
              : { type: "transport", failure: asFailure(e) as TransportFailure };
          settle(k, r);
        },
      );
    }
  }, [feed, currentTickets, session, owner]);

  // Rendu partagé, créé à la première vignette à dessiner.
  const renderer = useRef<SharedRenderer | null>(null);
  const [rendererFailed, setRendererFailed] = useState(false);
  const [restorations, setRestorations] = useState(0);
  useEffect(
    () => () => {
      renderer.current?.dispose();
      renderer.current = null;
    },
    [],
  );
  const draw = useCallback(
    (canvas: HTMLCanvasElement, r: Extract<FrameResult, { type: "ready" }>): boolean => {
      if (renderer.current === null && !rendererFailed) {
        try {
          renderer.current = createRenderer({
            lost: () => undefined,
            restored: () => setRestorations((x) => x + 1),
          });
        } catch (e) {
          console.error("thumbnail renderer unavailable", e);
          queueMicrotask(() => setRendererFailed(true));
          return false;
        }
      }
      if (renderer.current === null) return false;
      const d = r.planes.descriptor;
      return renderer.current.drawInto(canvas, r.planes, THUMB_OPTIONS, { width: d.out_width, height: d.out_height });
    },
    [createRenderer, rendererFailed],
  );

  // Messages d'erreur et d'avertissement : repères, LED des vignettes, F8 / Maj+F8.
  const issues = useIssues(session, counts);
  const onFrame = useMemo(() => (video === null ? new Map<number, "error" | "warning">() : issuesByFrame(issues.rows, video)), [issues.rows, video]);
  const goToMessage = (seq: number): void => {
    if (session === null) return;
    client.query("report_target", { session, seq }).then(
      (ref) => {
        if (ref !== null && ref.pres_idx !== null) go(ref.pres_idx, ref.video);
        else setNotice(t("nav-message-no-frame"));
      },
      (e: unknown) => {
        const f = asFailure(e);
        setNotice(failureText(f).message);
      },
    );
  };
  const stepIssue = (dir: 1 | -1): void => {
    if (video === null || presIdx === null) return;
    const row = nextIssue(issues.rows, video, presIdx, dir);
    // Rien trouvé : « aucune erreur » seulement si la liste est entière et à jour.
    if (row === null && issues.error !== null) setNotice(t("nav-issues-unavailable", { reason: failureText(issues.error).message }));
    else if (row === null && issues.pending) setNotice(t("nav-issues-reading"));
    else if (row === null && issues.truncated) setNotice(t("nav-issues-truncated", { n: n(MAX_ISSUES) }));
    else if (row === null) setNotice(t(dir === 1 ? "nav-no-next-issue" : "nav-no-prev-issue"));
    else goToMessage(row.seq);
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
      run: () => goTarget(targets?.[id]),
      enabled: arrowsFree,
    })),
    { keys: "Ctrl+G", run: focusGoto, enabled: () => navOn },
    { keys: "F8", run: () => stepIssue(1), enabled: () => navOn },
    { keys: "Shift+F8", run: () => stepIssue(-1), enabled: () => navOn },
  ];
  useShortcuts(shortcuts);

  const navButton = (id: ButtonId): JSX.Element => {
    const target = targets?.[id];
    const on = navOn && target?.type === "frame";
    const intra = id === "prev_intra" || id === "next_intra";
    const icon = (
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d={ICONS[id]} />
      </svg>
    );
    const forward = id === "next" || id === "next_intra" || id === "last";
    return (
      <Tooltip key={id} content={t(`nav-${id.replace("_", "-")}-tip`)} shortcut={t(BUTTON_KEYS[id].label)}>
        <button
          type="button"
          className="nav-button mono"
          data-testid={`nav-${id}`}
          aria-label={t(`nav-${id.replace("_", "-")}`)}
          aria-disabled={!on || undefined}
          onClick={on ? () => goTarget(target) : undefined}
        >
          {!forward && icon}
          {intra && <span translate="no">I</span>}
          {forward && icon}
        </button>
      </Tooltip>
    );
  };

  const cardTip = (i: FrameItem, imageError: string | null): string => {
    const parts = [t("thumb-tip-indexes", { dec: n(i.decode_idx), pres: n(i.pres_idx) })];
    parts.push(t("thumb-tip-offset", { offset: n(i.offset) }));
    if (i.packet !== null) parts.push(t("thumb-tip-packet", { packet: n(i.packet) }));
    parts.push(
      i.pts === null
        ? t("thumb-tip-no-pts")
        : t(i.pts_estimated ? "thumb-tip-pts-estimated" : "thumb-tip-pts", { pts: n(i.pts) }),
    );
    let tip = parts.join(t("thumb-tip-sep"));
    if (!i.decodable) tip += `\n${t("thumb-tip-undecodable")}`;
    if (i.damaged) tip += `\n${t("thumb-tip-damaged")}`;
    if (imageError !== null) tip += `\n${imageError}`;
    return tip;
  };

  // Un seul arrêt de tabulation dans la liste : la vignette courante (sinon la première).
  const tabStop = items.some((i) => i.pres_idx === presIdx) ? presIdx : (items[0]?.pres_idx ?? null);
  const card = (i: FrameItem): JSX.Element => {
    const isCur = i.pres_idx === presIdx;
    const ticket = currentTickets?.get(i.pres_idx);
    const result = ticket === undefined || session === null ? undefined : results.get(`${session}:${ticket}`);
    const refused =
      thumbsFailed !== null && thumbsFailed.key === appliedKey && appliedKey === thumbsKey ? thumbsFailed.error : null;
    const imageError = rendererFailed
      ? t("thumb-render-unavailable")
      : refused !== null && ticket === undefined
        ? failureText(refused).message
        : result?.type === "failed"
          ? failureText(new EngineFailure(result.error)).message
          : result?.type === "transport"
            ? failureText(result.failure).message
            : null;
    const issue = onFrame.get(i.pres_idx);
    const typeText = i.rap.type === "idr" ? "IDR" : i.picture;
    return (
      <Tooltip key={i.pres_idx} content={cardTip(i, imageError)}>
        <button
          type="button"
          role="option"
          aria-selected={isCur}
          tabIndex={i.pres_idx === tabStop ? 0 : -1}
          aria-label={t("thumb-label", { pres: n(i.pres_idx), type: typeText })}
          className={isCur ? "thumb current" : "thumb"}
          data-testid="thumb"
          data-pres={i.pres_idx}
          data-dec={i.decode_idx}
          data-picture={i.picture}
          data-rap={i.rap.type}
          data-closed-gop={i.rap.type === "intra" ? i.rap.closed_gop : undefined}
          data-decodable={i.decodable}
          onClick={() => go(i.pres_idx)}
        >
          <span className="thumb-image" style={{ height: imgH }}>
            {i.decodable ? (
              <ThumbImage result={result} failed={imageError !== null} draw={draw} restorations={restorations} />
            ) : (
              <span className="thumb-bad" data-testid="thumb-undecodable">
                {t("thumb-undecodable")}
              </span>
            )}
            <span className={`thumb-type thumb-type-${i.picture.toLowerCase()} mono`} data-testid="thumb-type" translate="no">
              {typeText}
            </span>
            {issue !== undefined && (
              <span className="thumb-led">
                <Led state={issue === "error" ? "err" : "warn"} size={11} label={t(LED_LABEL_IDS[issue === "error" ? "err" : "warn"])} />
              </span>
            )}
            <span className="thumb-tags">
              {paramTags(i.param_sets).map((tag) => (
                <span key={tag} className="thumb-tag mono" data-testid="thumb-tag" translate="no">
                  {tag}
                </span>
              ))}
            </span>
          </span>
          <span className="thumb-nums mono">
            <span className="thumb-dec" data-testid="thumb-dec">
              {n(i.decode_idx)}
            </span>
            <span className="thumb-pres" data-testid="thumb-pres">
              {t("thumb-pres", { pres: n(i.pres_idx) })}
            </span>
          </span>
        </button>
      </Tooltip>
    );
  };

  // Focus dans la liste : il suit la vignette courante (flèches, Début, Fin). Vignette focalisée
  // retirée (molette) : le focus irait au corps de la page ; il passe à l'arrêt de tabulation
  // (vignette courante, sinon la première montrée).
  const focusInList = useRef(false);
  const onListFocus = (): void => {
    focusInList.current = true;
  };
  const onListBlur = (e: FocusEvent<HTMLDivElement>): void => {
    const target = e.target;
    const list = e.currentTarget;
    if (e.relatedTarget instanceof Node && list.contains(e.relatedTarget)) return;
    // Un retrait du document peut aussi rendre le focus (Chromium) : seul un vrai départ compte.
    queueMicrotask(() => {
      if (target.isConnected) focusInList.current = false;
    });
  };
  const shownKey = items.map((i) => i.pres_idx).join(",");
  useEffect(() => {
    const list = listRef.current;
    if (list === null || presIdx === null) return;
    const active = document.activeElement;
    const dropped = focusInList.current && (active === null || active === document.body);
    if (!list.contains(active) && !dropped) return;
    const target =
      list.querySelector<HTMLElement>(`[data-pres="${presIdx}"]`) ??
      (dropped && tabStop !== null ? list.querySelector<HTMLElement>(`[data-pres="${tabStop}"]`) : null);
    target?.focus();
  }, [presIdx, shownKey, tabStop]);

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
  const markerTip = (seq: number, count: number): string => {
    const row = issues.rows.find((r) => r.seq === seq);
    const text = row === undefined ? "" : msg(row.description);
    return count > 1 ? t("bar-marker-more", { message: text, more: count - 1 }) : text;
  };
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
            onFocus={onListFocus}
            onBlur={onListBlur}
          >
            {items.map(card)}
            {winError !== null && items.length === 0 && (
              <div className="thumbs-error" role="alert">
                <Led state="err" size={14} label={t(LED_LABEL_IDS.err)} />
                <span>{winError}</span>
              </div>
            )}
          </div>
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
        markerTip={markerTip}
        markersNote={markersNote}
        cursorFraction={cursorFraction}
        onFrame={(p) => go(p)}
        onMarker={goToMessage}
      />
    </div>
  );
}
