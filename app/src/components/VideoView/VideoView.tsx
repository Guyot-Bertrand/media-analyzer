// Vue Vidéo (VideoView.dc.html) : image courante décodée par le moteur et dessinée en WebGL2
// (`video/gl.ts`), zoom au plus proche voisin (Ajusté, 50 à 400 %), composantes Y/U/V, grilles de
// slices et de tiles avec leur transparence, overlays futurs inactifs, valeurs sous le pointeur,
// mode de décodage, états (chargement discret qui garde l'image précédente, image non décodable avec
// « aller à l'image I suivante » et « Voir dans le rapport » quand le moteur a un message pour elle,
// erreur de lecture affichée sur l'image gardée).
//
// Règle (report `Viewport::normalized`) : le tracé et la conversion d'écran à source suivent la
// région et la taille de sortie **rendues** (`FrameDescriptor`), jamais la demande.
import { MAX_PAGE, type FrameData, type NavTarget } from "@contract";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type JSX,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { asFailure, EngineFailure, TransportFailure } from "../../api/errors";
import { errorOf, useEngineQuery, valueOf, type QueryState } from "../../hooks/useEngineQuery";
import { useShortcuts, type Shortcut } from "../../hooks/useShortcuts";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { useApp, useAppStore, useClient } from "../../store/context";
import { attachVideoView, notePainted } from "../../store/painted";
import { registerVideoFocus } from "../../store/videoFocus";
import { FrameFeed } from "../../video/feed";
import { createGlRenderer, type ContextEvents, type FrameRenderer } from "../../video/gl";
import { bitDepth, sampleAt, screenToSource, type Planes, type Sample, type Zoom } from "../../video/pixels";
import {
  ZOOMS,
  clampCenter,
  drawnRect,
  nextZoom,
  viewRequest,
  zoomScale,
  type Point,
  type Size,
} from "../../video/viewport";
import { EmptyState, ViewError, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { messageToReveal, revealInReport } from "../ReportTable/reveal";
import { isLost, lostDetail, lostLabel, typeLetter } from "../ThumbnailBar/lost";
import { Tooltip } from "../Tooltip/Tooltip";
import { locate, useGridLayouts } from "./grid";
import "./VideoView.css";

/** Image affichée et la géométrie avec laquelle elle a été demandée. */
interface Shown {
  planes: Planes;
  scale: number;
  center: Point;
  /** Clé de la demande qui l'a rendue. */
  key: string;
}

/** Échec de la dernière demande, pour l'image `presIdx`. */
interface Failed {
  error: Failure;
  presIdx: number;
}

const DEFAULT_ALPHA = 70;
/** Pas du réglage de transparence au clavier (T / Maj+T). */
const ALPHA_STEP = 10;

/** Raccourcis de la vue (lus aussi par le dialogue « Raccourcis clavier »). */
export const VIDEO_SHORTCUTS = {
  zoomIn: "Ctrl++",
  zoomInShift: "Ctrl+Shift++",
  zoomInEquals: "Ctrl+=",
  zoomOut: "Ctrl+-",
  fit: "Ctrl+0",
  planeY: "Shift+Y",
  planeU: "Shift+U",
  planeV: "Shift+V",
  slices: "G",
  tiles: "Shift+G",
  alphaUp: "T",
  alphaDown: "Shift+T",
} as const;

/** Taille d'un élément, suivie (boîte mesurée au montage, puis `ResizeObserver`). */
function useSize(ref: React.RefObject<HTMLElement | null>): Size {
  const [size, setSize] = useState<Size>({ width: 0, height: 0 });
  useLayoutEffect(() => {
    const el = ref.current;
    if (el === null) return;
    const measure = (): void => {
      const r = el.getBoundingClientRect();
      setSize((s) =>
        s.width === Math.floor(r.width) && s.height === Math.floor(r.height)
          ? s
          : { width: Math.floor(r.width), height: Math.floor(r.height) },
      );
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return size;
}

/** Données de l'image `decodeIdx` : dernière valeur reçue, si elle est de cette image. */
function dataOf(q: QueryState<FrameData>, decodeIdx: number | null): FrameData | null {
  const v = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;
  return v !== null && v.entry.decode_idx === decodeIdx ? v : null;
}


/** Bouton de bascule de la barre d'outils (`aria-pressed`), avec son infobulle. */
function Toggle({
  label,
  tip,
  shortcut,
  on,
  disabled = false,
  className,
  onToggle,
  children,
}: {
  label?: string;
  tip: string;
  shortcut?: string;
  on: boolean;
  disabled?: boolean;
  className: string;
  onToggle: () => void;
  children: React.ReactNode;
}): JSX.Element {
  return (
    <Tooltip content={tip} {...(shortcut === undefined ? {} : { shortcut })}>
      <button
        type="button"
        className={className}
        aria-label={label}
        aria-pressed={on && !disabled}
        aria-disabled={disabled || undefined}
        onClick={disabled ? undefined : onToggle}
      >
        {children}
      </button>
    </Tooltip>
  );
}

export function VideoView({
  compact = false,
  createRenderer = createGlRenderer,
}: {
  /** Fenêtre étroite : paliers de zoom dans la liste seulement. */
  compact?: boolean;
  /** Moteur de rendu (simulé par les tests de composant). */
  createRenderer?: (canvas: HTMLCanvasElement, events: ContextEvents) => FrameRenderer;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const uiLocale = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, uiLocale);
  const client = useClient();
  const store = useAppStore();
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const current = useApp((s) => s.current);
  const decodeMode = useApp((s) => (s.current === null ? undefined : s.decodeMode[s.current.video]));
  const failureText = useFailureText();

  // Options d'affichage.
  const [zoom, setZoom] = useState<Zoom>("fit");
  const [show, setShow] = useState({ y: true, u: true, v: true });
  const [grids, setGrids] = useState({ slices: true, tiles: true });
  const [alpha, setAlpha] = useState(DEFAULT_ALPHA);
  const [center, setCenter] = useState<Point | null>(null);

  // Image : taille connue de la piste, image affichée, demande en cours, dernier échec.
  const video = current?.video ?? null;
  const presIdx = current?.presIdx ?? null;
  const owner = sessionId === null || video === null ? null : `${sessionId}:${video}`;
  const [full, setFull] = useState<{ owner: string; size: Size } | null>(null);
  const [shown, setShown] = useState<(Shown & { owner: string }) | null>(null);
  // Dernière demande réglée (image, échec) : toute autre demande courante est en cours.
  const [settled, setSettled] = useState<string | null>(null);
  const [failed, setFailed] = useState<(Failed & { owner: string }) | null>(null);
  const [retry, setRetry] = useState(0);
  const fullSize = full !== null && full.owner === owner ? full.size : null;
  // Jamais l'image d'une autre session ou d'une autre piste.
  const image = shown !== null && shown.owner === owner ? shown : null;
  // Seul l'échec de l'image courante s'affiche (une autre image demandée l'efface).
  const failure = failed !== null && failed.owner === owner && failed.presIdx === presIdx ? failed : null;

  const stageRef = useRef<HTMLDivElement>(null);
  const view = useSize(stageRef);
  const [renderer, setRenderer] = useState<FrameRenderer | null>(null);
  const [rendererFailed, setRendererFailed] = useState(false);
  // Contexte WebGL perdu (pilote, mémoire du GPU) ; chaque restauration redessine.
  const [contextLost, setContextLost] = useState(false);
  const [restorations, setRestorations] = useState(0);
  const [drawFailed, setDrawFailed] = useState(false);

  const feed = useMemo(() => new FrameFeed(client), [client]);
  useEffect(() => feed.attach(), [feed]);

  // Moteur de rendu créé une fois, au montage du canvas (rendu par la référence de rappel).
  const makeRenderer = useRef(createRenderer);
  const attachCanvas = useCallback((canvas: HTMLCanvasElement | null) => {
    if (canvas === null) return;
    let r: FrameRenderer;
    try {
      r = makeRenderer.current(canvas, {
        lost: () => setContextLost(true),
        restored: () => {
          setContextLost(false);
          setRestorations((n) => n + 1);
        },
      });
    } catch (e) {
      console.error("video renderer unavailable", e);
      setRendererFailed(true);
      return;
    }
    setRenderer(r);
    return () => {
      r.dispose();
      setRenderer(null);
    };
  }, []);

  // Demande de l'image courante pour la vue.
  const scale = zoomScale(zoom, fullSize, view);
  const viewCenter = fullSize === null ? { x: 0, y: 0 } : clampCenter(center, fullSize, view, scale);
  const req = viewRequest(fullSize, view, scale, viewCenter);
  const canAsk = ready && sessionId !== null && video !== null && presIdx !== null && view.width > 0 && view.height > 0;
  const requestKey = canAsk
    ? JSON.stringify({ sessionId, video, presIdx, req, retry })
    : null;
  // Chargement visible dès le rendu où la demande change, pas seulement après l'effet.
  const pending = requestKey !== null && settled !== requestKey;
  // Entrées de la demande, relues par l'effet (mises à jour avant lui, à chaque rendu).
  const job = useRef({ sessionId, video, presIdx, req, zoom, center, view, owner });
  useLayoutEffect(() => {
    job.current = { sessionId, video, presIdx, req, zoom, center, view, owner };
  });
  const seq = useRef(0);
  useEffect(() => {
    const j = job.current;
    if (requestKey === null || j.sessionId === null || j.video === null || j.presIdx === null || j.owner === null) {
      return;
    }
    const id = ++seq.current;
    const own = j.owner;
    const key = requestKey;
    const pres = j.presIdx;
    feed
      .request(j.sessionId, { video: j.video, pres_idx: pres, ...j.req })
      .then(
        (result) => {
          if (id !== seq.current) return;
          setSettled(key);
          if (result.type === "ready") {
            const d = result.planes.descriptor;
            const size = { width: d.full_width, height: d.full_height };
            // Géométrie relue avec la taille réelle (inconnue à la première image).
            const s = zoomScale(j.zoom, size, j.view);
            setShown({
              owner: own,
              key,
              planes: result.planes,
              scale: s,
              center: clampCenter(j.center, size, j.view, s),
            });
            setFull((f) =>
              f !== null && f.owner === own && f.size.width === size.width && f.size.height === size.height
                ? f
                : { owner: own, size },
            );
            setFailed(null);
          } else if (result.type === "failed") {
            // Demande courante annulée (rare : une autre demande de vue l'a remplacée) : affichée
            // comme un échec, avec Réessayer, plutôt qu'un chargement sans fin.
            setFailed({ owner: own, presIdx: pres, error: new EngineFailure(result.error) });
          } else {
            // Pixels déjà libérés par le moteur (204 : remplacés par des demandes plus récentes) :
            // demande comme annulée, avec Réessayer.
            setFailed({ owner: own, presIdx: pres, error: new EngineFailure({ type: "cancelled" }) });
          }
        },
        (e: unknown) => {
          if (id !== seq.current) return;
          setSettled(key);
          setFailed({ owner: own, presIdx: pres, error: asFailure(e) });
        },
      );
  }, [feed, requestKey]);

  // Tracé : région rendue, à l'échelle et au centre de sa demande.
  // Image de la demande courante : zoom et centre courants (un zoom qui ne change pas la demande,
  // image entière agrandie, se suit aussitôt) ; sinon ceux de sa demande, jusqu'à la suivante.
  const sameRequest = image !== null && image.key === requestKey;
  const drawn =
    image === null
      ? null
      : sameRequest
        ? drawnRect(image.planes.descriptor, view, scale, viewCenter)
        : drawnRect(image.planes.descriptor, view, image.scale, image.center);
  const undecodable =
    failure !== null &&
    failure.error instanceof EngineFailure &&
    failure.error.error.type === "not_decodable";
  // Échec du tracé : signalé dans la vue (état posé hors de l'effet, à la microtâche suivante).
  const drawFailedRef = useRef(false);
  useLayoutEffect(() => {
    if (renderer === null || image === null || drawn === null) return;
    let ok = true;
    try {
      renderer.draw(image.planes, { zoom, show }, { width: drawn.width, height: drawn.height });
    } catch (e) {
      console.error("video draw failed", e);
      ok = false;
    }
    if (drawFailedRef.current === !ok) return;
    drawFailedRef.current = !ok;
    queueMicrotask(() => setDrawFailed(!ok));
  }, [renderer, image, zoom, show, drawn?.width, drawn?.height, restorations]); // eslint-disable-line react-hooks/exhaustive-deps

  // Vue montée : un saut en attente (« Aller à » au-delà de l'index) attend son image peinte ; image
  // tracée, elle est peinte à l'image d'écran suivante. Un échec ou un moteur de rendu absent : rien
  // ne sera peint, l'attente finit aussi.
  useEffect(() => attachVideoView(store), [store]);
  // Cible du focus après « Aller à » (`focusVideo`).
  const viewRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => (viewRef.current === null ? undefined : registerVideoFocus(store, viewRef.current)), [store]);
  useEffect(() => {
    if (image === null || sessionId === null || drawFailed) return;
    const d = image.planes.descriptor;
    const frame = { session: sessionId, video: d.video, presIdx: d.pres_idx };
    const id = requestAnimationFrame(() => notePainted(store, frame));
    return () => cancelAnimationFrame(id);
  }, [image, sessionId, drawFailed, store]);
  useEffect(() => {
    if (sessionId === null || video === null || presIdx === null) return;
    if (failure !== null || rendererFailed || drawFailed) notePainted(store, { session: sessionId, video, presIdx });
  }, [failure, rendererFailed, drawFailed, sessionId, video, presIdx, store]);

  // Données de l'image affichée (grilles, type d'image, bloc sous le pointeur), lues une seule fois
  // avec le panneau Données.
  const shownDesc = image?.planes.descriptor ?? null;
  const dataReq =
    sessionId !== null && shownDesc !== null
      ? { session: sessionId, video: shownDesc.video, decode_idx: shownDesc.decode_idx }
      : null;
  const frameData = dataOf(useEngineQuery("frame_data", dataReq, { shared: true }), shownDesc?.decode_idx ?? null);
  const { slices, tiles } = useGridLayouts(frameData);
  const tilesView = frameData?.tiles ?? null;

  // Image I suivante, pour une image non décodable.
  const [nextI, setNextI] = useState<{ key: string; target: NavTarget } | null>(null);
  const badKey = undecodable && owner !== null ? `${owner}:${presIdx}` : null;
  useEffect(() => {
    if (badKey === null || sessionId === null || video === null || presIdx === null) return;
    let live = true;
    client.answer("nav_targets", { session: sessionId, video, mode: "all", pres_idx: presIdx }).then(
      (targets) => {
        if (live) setNextI({ key: badKey, target: targets.next_intra });
      },
      (e: unknown) => {
        // Échec du moteur ou du transport : « inconnue », dit dans la vue ; seul l'inattendu se journalise.
        if (!(e instanceof EngineFailure || e instanceof TransportFailure)) console.error("nav_targets failed", e);
        if (live) setNextI({ key: badKey, target: { type: "unknown" } });
      },
    );
    return () => {
      live = false;
    };
  }, [client, badKey, sessionId, video, presIdx]);
  const nextTarget = nextI !== null && nextI.key === badKey ? nextI.target : null;
  const goNextI = (): void => {
    if (nextTarget?.type === "frame") store.getState().setCurrent(nextTarget.pres_idx);
  };

  // Message de l'image non décodable (« Voir dans le rapport ») : son rang de décodage, puis les
  // messages que le moteur rattache à l'image (`report_of_frame`, relus quand les compteurs du rapport
  // changent). Lus pour une image non décodable seulement : un pas d'image ne lit rien de plus.
  // Lecture en échec (rang ou messages) : dite avec « Réessayer », jamais présentée comme « aucun
  // message ».
  const [badAttempt, setBadAttempt] = useState(0);
  const taken = useApp((s) => s.videoTaken);
  const badBase = badKey !== null && sessionId !== null && video !== null ? { session: sessionId, video } : null;
  const badWindowQ = useEngineQuery(
    "frames_window",
    badBase !== null && presIdx !== null ? { ...badBase, mode: "all", pres_idx: presIdx, count: 1 } : null,
    { attempt: badAttempt },
  );
  const badWindow = valueOf(badWindowQ);
  const badItem = badBase !== null && badWindow?.video === video ? (badWindow.items.find((i) => i.pres_idx === presIdx) ?? null) : null;
  const ofFrameQ = useEngineQuery(
    "report_of_frame",
    badBase !== null && badItem !== null ? { ...badBase, decode_idx: badItem.decode_idx, limit: MAX_PAGE } : null,
    { refreshOn: (e) => e.type === "report_counts" && e.session === sessionId, attempt: badAttempt, version: String(taken) },
  );
  const ofFrame = valueOf(ofFrameQ);
  const badReadError = badBase === null ? null : (errorOf(badWindowQ) ?? (badItem === null ? null : errorOf(ofFrameQ)));
  const badMessage =
    badReadError === null && badItem !== null && ofFrame !== null && ofFrame.video === video && ofFrame.decode_idx === badItem.decode_idx
      ? messageToReveal(ofFrame.rows)
      : null;

  // Pointeur : valeurs sous le curseur, déplacement par glisser.
  const [hover, setHover] = useState<{ x: number; y: number; sample: Sample | null } | null>(null);
  const drag = useRef<{ px: number; py: number; from: Point; scale: number } | null>(null);
  const local = (e: { clientX: number; clientY: number }): { px: number; py: number } => {
    const r = stageRef.current?.getBoundingClientRect();
    return { px: e.clientX - (r?.left ?? 0), py: e.clientY - (r?.top ?? 0) };
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>): void => {
    const { px, py } = local(e);
    const d = drag.current;
    if (d !== null) {
      setCenter({ x: d.from.x - (px - d.px) / d.scale, y: d.from.y - (py - d.py) / d.scale });
    }
    if (image === null || drawn === null || undecodable) {
      setHover(null);
      return;
    }
    const desc = image.planes.descriptor;
    const at = screenToSource(px, py, desc, {
      x: drawn.x,
      y: drawn.y,
      scale: drawn.width / desc.region.width,
    });
    // Sortie réduite (sous 100 %) : ses échantillons sont des moyennes, pas ceux du pixel source.
    const exact = desc.out_width === desc.region.width && desc.out_height === desc.region.height;
    setHover(at === null ? null : { ...at, sample: exact ? sampleAt(image.planes, at.x, at.y) : null });
  };
  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>): void => {
    // Glisser sur l'image seulement : un bouton de la scène (état, message) garde son clic, que la
    // capture du pointeur détournerait vers la scène.
    if (e.button !== 0 || image === null || state !== null || (e.target as Element).closest("button") !== null) {
      return;
    }
    const { px, py } = local(e);
    drag.current = { px, py, from: viewCenter, scale };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  };
  const endDrag = (): void => {
    drag.current = null;
  };

  const fitScale = zoomScale("fit", fullSize, view);
  const zoomBy = useCallback(
    (dir: 1 | -1) => setZoom((z) => nextZoom(z, fitScale, dir)),
    [fitScale],
  );
  const fit = (): void => {
    setZoom("fit");
    setCenter(null);
  };
  // Molette : zoom (écouteur non passif, pour empêcher le défilement de la page).
  useEffect(() => {
    const el = stageRef.current;
    if (el === null) return;
    const onWheel = (e: WheelEvent): void => {
      if (e.deltaY === 0) return;
      e.preventDefault();
      zoomBy(e.deltaY < 0 ? 1 : -1);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [zoomBy]);

  const toggleShow = (k: "y" | "u" | "v"): void => setShow((s) => ({ ...s, [k]: !s[k] }));
  const toggleGrid = (k: "slices" | "tiles"): void => setGrids((g) => ({ ...g, [k]: !g[k] }));
  const shortcuts: Shortcut[] = [
    { keys: VIDEO_SHORTCUTS.zoomIn, run: () => zoomBy(1) },
    { keys: VIDEO_SHORTCUTS.zoomInShift, run: () => zoomBy(1) },
    { keys: VIDEO_SHORTCUTS.zoomInEquals, run: () => zoomBy(1) },
    { keys: VIDEO_SHORTCUTS.zoomOut, run: () => zoomBy(-1) },
    { keys: VIDEO_SHORTCUTS.fit, run: fit },
    { keys: VIDEO_SHORTCUTS.planeY, run: () => toggleShow("y") },
    { keys: VIDEO_SHORTCUTS.planeU, run: () => toggleShow("u") },
    { keys: VIDEO_SHORTCUTS.planeV, run: () => toggleShow("v") },
    { keys: VIDEO_SHORTCUTS.slices, run: () => toggleGrid("slices") },
    { keys: VIDEO_SHORTCUTS.tiles, run: () => toggleGrid("tiles") },
    { keys: VIDEO_SHORTCUTS.alphaUp, run: () => setAlpha((a) => Math.min(100, a + ALPHA_STEP)) },
    { keys: VIDEO_SHORTCUTS.alphaDown, run: () => setAlpha((a) => Math.max(0, a - ALPHA_STEP)) },
  ];
  useShortcuts(shortcuts);

  const pct = (z: Zoom): number => (z === "fit" ? Math.round(fitScale * 100) : z);
  const zoomText = zoom === "fit" ? t("video-zoom-fit-pct", { pct: pct("fit") }) : t("video-zoom-pct", { pct: zoom });
  const tilesTip =
    tilesView === null || tiles === null
      ? t("video-tiles-none-tip")
      : t("video-tiles-tip", { cols: tiles.xs.length - 1, rows: tiles.ys.length - 1 });

  // Superpositions : grilles, en coordonnées source de la région rendue.
  const overlays = (): JSX.Element | null => {
    if (image === null || drawn === null) return null;
    const r = image.planes.descriptor.region;
    const sx = drawn.width / r.width;
    const sy = drawn.height / r.height;
    const box: CSSProperties = { left: drawn.x, top: drawn.y, width: drawn.width, height: drawn.height };
    const inRegion = (x: number, y: number): boolean => x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height;
    const showSlices = grids.slices && slices !== null;
    const showTiles = grids.tiles && tiles !== null;
    if (!showSlices && !showTiles) return null;
    return (
      <div className="video-grids" data-testid="video-grids" aria-hidden="true" style={{ ...box, opacity: alpha / 100 }}>
        <svg className="video-grid-lines" viewBox={`${r.x} ${r.y} ${r.width} ${r.height}`} preserveAspectRatio="none">
          {showSlices && <path className="video-grid-slices" d={slices.path} />}
          {showTiles && <path className="video-grid-tiles" d={tiles.path} />}
        </svg>
        {showSlices &&
          slices.labels
            .filter((l) => inRegion(l.x, l.y))
            .map((l) => (
              <span
                key={`s${l.text}`}
                className="video-grid-label video-grid-label-slice mono"
                translate="no"
                style={{ left: (l.x - r.x) * sx + 4, top: (l.y - r.y) * sy + 3 }}
              >
                {l.text}
              </span>
            ))}
        {showTiles &&
          tiles.labels
            .filter((l) => inRegion(l.x - 1, l.y))
            .map((l) => (
              <span
                key={`t${l.text}`}
                className="video-grid-label video-grid-label-tile mono"
                translate="no"
                style={{ right: drawn.width - (l.x - r.x) * sx + 4, top: (l.y - r.y) * sy + 3 }}
              >
                {l.text}
              </span>
            ))}
      </div>
    );
  };

  // Contenu de la scène selon l'état.
  let state: JSX.Element | null = null;
  if (rendererFailed) {
    state = <EmptyState led="err" title={t("video-webgl-unavailable")} live="alert" />;
  } else if (contextLost) {
    state = <EmptyState led="warn" title={t("video-context-lost")} body={t("video-context-lost-body")} live="alert" />;
  } else if (drawFailed) {
    state = <EmptyState led="err" title={t("video-draw-failed")} live="alert" />;
  } else if (undecodable && failure !== null && presIdx !== null) {
    // Début perdu : le libellé et le détail de sa vignette, dès que l'image est lue.
    const lost = badItem !== null && isLost(badItem) ? badItem : null;
    const title = lost === null ? t("video-bad-title", { n: n(presIdx) }) : lostLabel(t, lost.lost);
    const body = lost === null ? failureText(failure.error).message : lostDetail(t, lost).join("\n");
    const canGo = nextTarget?.type === "frame";
    state = (
      <EmptyState led="warn" title={title} body={body} live="alert">
        <Tooltip content={t(canGo || nextTarget === null ? "video-bad-next-tip" : "video-bad-next-none-tip")}>
          <button
            type="button"
            className="button button-primary"
            aria-disabled={!canGo || undefined}
            onClick={canGo ? goNextI : undefined}
          >
            {t("video-bad-next")}
          </button>
        </Tooltip>
        {badReadError !== null && (
          <span className="video-bad-report-failed" role="status" data-testid="video-bad-report-failed">
            {t("video-bad-report-failed", { reason: failureText(badReadError).message })}
          </span>
        )}
        {badReadError !== null && (
          <Tooltip content={t("view-retry-tip")}>
            <button type="button" className="button button-secondary" onClick={() => setBadAttempt((x) => x + 1)}>
              {t("action-retry")}
            </button>
          </Tooltip>
        )}
        {badMessage !== null && (
          <Tooltip content={t("video-bad-report-tip")}>
            <button type="button" className="button button-secondary" onClick={() => revealInReport(store, badMessage)}>
              {t("video-bad-report")}
            </button>
          </Tooltip>
        )}
      </EmptyState>
    );
  } else if (image === null && failure !== null) {
    state = <ViewError error={failure.error} onRetry={() => setRetry((x) => x + 1)} />;
  } else if (image === null && presIdx !== null && pending) {
    state = (
      <EmptyState led="run" title={t("video-loading", { n: n(presIdx) })} body={t("video-loading-sub")} live="status" />
    );
  }

  // Échec sur une image gardée (lecture interrompue, fichier modifié…) : message sur l'image.
  const keptFailure = image !== null && failure !== null && !undecodable ? failureText(failure.error) : null;
  const desc = image?.planes.descriptor ?? null;
  const mode = decodeMode ?? desc?.mode ?? "unknown";
  const depth = desc === null ? 10 : bitDepth(desc.layout);
  const where = (): string => {
    if (hover === null) return "";
    const at = locate(hover.x, hover.y, slices, tiles);
    const parts: string[] = [];
    if (at.block !== null) {
      const unit = frameData?.sequence?.codec === "hevc" || tilesView !== null ? "video-where-ctb" : "video-where-mb";
      parts.push(t(unit, { col: at.block[0], row: at.block[1] }));
    }
    if (at.slice !== null) parts.push(t("video-where-slice", { n: at.slice }));
    if (at.tile !== null) parts.push(t("video-where-tile", { n: at.tile }));
    return parts.join(t("video-where-sep"));
  };

  return (
    <div className={compact ? "video-view compact" : "video-view"} data-testid="video-view" ref={viewRef} tabIndex={-1}>
      <div role="toolbar" aria-label={t("video-toolbar")} className="video-toolbar">
        <div role="group" aria-label={t("video-zoom")} className="video-group">
          <Tooltip content={t("video-zoom-out-tip")} shortcut="Ctrl+-">
            <button type="button" className="video-zoom-step video-zoom-out" aria-label={t("video-zoom-out")} onClick={() => zoomBy(-1)}>
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
                <path d="M5 12h14" />
              </svg>
            </button>
          </Tooltip>
          <Tooltip content={t("video-zoom-tip")} shortcut="Ctrl+0">
            <select
              className="video-zoom-select mono"
              aria-label={t("video-zoom-level")}
              value={String(zoom)}
              onChange={(e) => {
                const v = e.target.value;
                setZoom(v === "fit" ? "fit" : (Number(v) as Zoom));
              }}
            >
              {ZOOMS.map((z) => (
                <option key={String(z)} value={String(z)}>
                  {z === zoom ? zoomText : z === "fit" ? t("video-zoom-fit") : t("video-zoom-pct", { pct: z })}
                </option>
              ))}
            </select>
          </Tooltip>
          <Tooltip content={t("video-zoom-in-tip")} shortcut="Ctrl++">
            <button type="button" className="video-zoom-step video-zoom-in" aria-label={t("video-zoom-in")} onClick={() => zoomBy(1)}>
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
                <path d="M5 12h14M12 5v14" />
              </svg>
            </button>
          </Tooltip>
          {!compact && (
            <div className="video-presets" data-testid="video-zoom-presets">
              {ZOOMS.map((z) => (
                <Toggle
                  key={String(z)}
                  tip={z === "fit" ? t("video-zoom-fit-tip") : t("video-zoom-pct-tip", { pct: z })}
                  {...(z === "fit" ? { shortcut: "Ctrl+0" } : {})}
                  on={zoom === z}
                  className="video-toggle video-preset mono"
                  onToggle={() => (z === "fit" ? fit() : setZoom(z))}
                >
                  {z === "fit" ? t("video-zoom-fit") : t("video-zoom-pct", { pct: z })}
                </Toggle>
              ))}
            </div>
          )}
        </div>
        <div aria-hidden="true" className="video-divider" />
        <div role="group" aria-label={t("video-comps")} className="video-group">
          <span className="video-group-label">{t("video-comps")}</span>
          {(["y", "u", "v"] as const).map((k) => (
            <Toggle
              key={k}
              tip={t(`video-${k}-tip`)}
              shortcut={`Shift+${k.toUpperCase()}`}
              on={show[k]}
              className="video-toggle video-comp mono"
              onToggle={() => toggleShow(k)}
            >
              <span translate="no">{k.toUpperCase()}</span>
            </Toggle>
          ))}
        </div>
        <div aria-hidden="true" className="video-divider" />
        <div role="group" aria-label={t("video-grids")} className="video-group">
          <span className="video-group-label">{t("video-grids")}</span>
          <Toggle tip={t("video-slices-tip")} shortcut="G" on={grids.slices} className="video-toggle video-grid-toggle" onToggle={() => toggleGrid("slices")}>
            <span aria-hidden="true" className="video-swatch video-swatch-slice" />
            {t("video-slices")}
          </Toggle>
          <Toggle
            tip={tilesTip}
            shortcut="Shift+G"
            on={grids.tiles}
            disabled={tilesView === null}
            className="video-toggle video-grid-toggle"
            onToggle={() => toggleGrid("tiles")}
          >
            <span aria-hidden="true" className="video-swatch video-swatch-tile" />
            {t("video-tiles")}
          </Toggle>
        </div>
        <div aria-hidden="true" className="video-divider" />
        <div role="group" aria-label={t("video-overlays")} className="video-group">
          <span className="video-group-label">{t("video-overlays")}</span>
          {(["block", "qp", "mv"] as const).map((k) => (
            <Tooltip key={k} content={t(`video-ovl-${k}-tip`)}>
              <button type="button" className="video-future" aria-disabled="true">
                {t(`video-ovl-${k}`)}
                <span className="video-soon">{t("video-soon")}</span>
              </button>
            </Tooltip>
          ))}
        </div>
        <label className="video-alpha">
          {t("video-alpha")}
          <Tooltip content={t("video-alpha-tip")} shortcut="T">
            <input
              type="range"
              min="0"
              max="100"
              value={alpha}
              aria-label={t("video-alpha")}
              onChange={(e) => setAlpha(Number(e.target.value))}
            />
          </Tooltip>
          <span className="video-alpha-value mono">{t("video-zoom-pct", { pct: alpha })}</span>
        </label>
      </div>

      <div className="video-body">
        <div
          ref={stageRef}
          className="video-stage"
          data-testid="video-stage"
          onPointerMove={onPointerMove}
          onPointerDown={onPointerDown}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
          onPointerLeave={() => {
            endDrag();
            setHover(null);
          }}
          onDoubleClick={fit}
        >
          <canvas
            ref={attachCanvas}
            className="video-canvas"
            data-testid="video-canvas"
            role="img"
            aria-label={t("video-img-alt")}
            hidden={image === null || state !== null}
            style={drawn === null ? undefined : { left: drawn.x, top: drawn.y, width: drawn.width, height: drawn.height }}
          />
          {state === null && overlays()}
          {state === null && desc !== null && (
            <div className="video-info mono" data-testid="video-info" data-dec={desc.decode_idx} data-pres={desc.pres_idx}>
              {frameData !== null && (
                <Tooltip content={t(frameData.entry.picture === "UNKNOWN" ? "type-unknown-tip" : "video-type-tip")}>
                  <span className={`video-type video-type-${frameData.entry.picture.toLowerCase()}`} tabIndex={0} translate="no">
                    {typeLetter(frameData.entry.picture)}
                  </span>
                </Tooltip>
              )}
              <span>{t("video-dec-pres", { dec: n(desc.decode_idx), pres: n(desc.pres_idx) })}</span>
              <Tooltip content={t("video-mode-tip")}>
                <span className="video-mode" data-testid="video-mode" data-mode={mode} tabIndex={0}>
                  {t(`video-mode-${mode}`)}
                </span>
              </Tooltip>
              {desc.corrupt && (
                <Tooltip content={t("video-corrupt-tip")}>
                  <span className="video-corrupt" tabIndex={0}>
                    {t("video-corrupt")}
                  </span>
                </Tooltip>
              )}
            </div>
          )}
          {state === null && pending && image !== null && presIdx !== null && (
            <div className="video-pending" role="status" data-testid="video-pending">
              <Led state="run" size={14} label={t(LED_LABEL_IDS.run)} />
              <span>{t("video-loading", { n: n(presIdx) })}</span>
            </div>
          )}
          {state === null && keptFailure !== null && failure !== null && (
            <div className="video-message" role="alert" data-testid="video-message">
              <Led state="warn" size={14} label={t(LED_LABEL_IDS.warn)} />
              <span>{keptFailure.message}</span>
              <Tooltip content={t("view-retry-tip")}>
                <button type="button" className="button button-secondary" onClick={() => setRetry((x) => x + 1)}>
                  {t("action-retry")}
                </button>
              </Tooltip>
            </div>
          )}
          {state !== null && <div className="video-state">{state}</div>}
        </div>
        <div className="video-cursorbar">
          <Tooltip content={t("video-cursor-tip")}>
            <span className="mono" data-testid="video-cursor" tabIndex={0}>
              {hover === null ? t("video-cursor-none") : t("video-cursor", { x: n(hover.x), y: n(hover.y) })}
            </span>
          </Tooltip>
          <Tooltip
            content={
              hover !== null && hover.sample === null
                ? t("video-values-reduced-tip")
                : t("video-values-tip", { bits: depth })
            }
          >
            <span className="mono" data-testid="video-values" tabIndex={0}>
              {hover?.sample == null
                ? t("video-values-none")
                : t("video-values", { y: hover.sample.y, u: hover.sample.u, v: hover.sample.v })}
            </span>
          </Tooltip>
          <Tooltip content={t("video-where-tip")}>
            <span className="mono" data-testid="video-where" tabIndex={0}>
              {where()}
            </span>
          </Tooltip>
          <div className="video-cursorbar-spacer" />
          <span className="video-hint">{t("video-hint")}</span>
        </div>
      </div>
    </div>
  );
}
