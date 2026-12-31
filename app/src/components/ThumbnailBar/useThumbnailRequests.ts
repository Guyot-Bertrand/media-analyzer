// Vignettes de la fenêtre : un ensemble par fenêtre (images décodables), demandé par
// `request_thumbnails` seulement quand la navigation est au repos (NAV.THUMB.04), puis lu ticket par
// ticket et dessiné par un seul contexte WebGL2 partagé.
import type { FrameItem, SessionId } from "@contract";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { EngineFailure, TransportFailure, asFailure } from "../../api/errors";
import { useAppStore, useClient } from "../../store/context";
import { isPainted, whenPainted } from "../../store/painted";
import { FrameFeed, type FrameResult } from "../../video/feed";
import type { ContextEvents, SharedRenderer } from "../../video/gl";
import type { ThumbResult } from "./ThumbCard";
import { NAV_IDLE_MS, NAV_PAINT_MAX_MS, thumbnailOut } from "./thumbnails";

/** Options du rendu des vignettes : image entière, toutes les composantes. */
const THUMB_OPTIONS = { zoom: "fit", show: { y: true, u: true, v: true } } as const;

/** Rapport largeur / hauteur supposé avant la première vignette rendue. */
const DEFAULT_ASPECT = 16 / 9;

/**
 * Demande appliquée : celle du rendu (`key` la désigne), aussitôt ; gardée telle quelle tant que
 * `defer` (navigation en cours) ou `hold` (nouvelle fenêtre en cours de lecture : la demande du
 * rendu est celle de la fenêtre précédente). Au montage de même : rien d'appliqué pendant `defer`
 * ou `hold`.
 */
export function useSettled<T>(key: string | null, req: T, defer: boolean, hold: boolean): { key: string; req: T } | null {
  const [settled, setSettled] = useState<{ key: string; req: T } | null>(
    key === null || defer || hold ? null : { key, req },
  );
  // Ajustement pendant le rendu : React refait aussitôt le rendu avec la nouvelle valeur.
  if (!defer && !hold && (settled?.key ?? null) !== key) setSettled(key === null ? null : { key, req });
  return settled;
}

/**
 * Vrai de chaque navigation (pas, saut, « Aller à », cran de molette) jusqu'à `NAV_IDLE_MS` après la
 * dernière : un ensemble lointain déplacerait la session de décodage unique (docs/05). Vrai aussi à
 * l'ouverture, qui est une navigation.
 *
 * Règle : seul ce qui change l'image courante (`navToken` : pas, saut, « Aller à », autre piste,
 * dont l'image courante devient la sienne) ou un nouveau cran (`notch` qui passe à une valeur non
 * nulle) relance l'attente. Le compte des crans remis à zéro (autre mode, autre portée) ou gardé
 * (« Recentrer ») ne la relance pas : un changement de mode est demandé aussitôt, qu'un cran l'ait
 * précédé ou non.
 *
 * Les `NAV_IDLE_MS` courent une fois l'image courante peinte par la vue (au plus `NAV_PAINT_MAX_MS`
 * après la navigation). Sinon, en décodage logiciel, un pas de plus de 150 ms lançait un lot de
 * vignettes avant sa propre image ; le lot prenait tous les processeurs, le pas suivant dépassait
 * 150 ms à son tour, et la navigation restait lente jusqu'à la fin (docs/28).
 */
function useNavigating(navToken: object | null, notch: number, session: SessionId | null, video: number | null, presIdx: number | null): boolean {
  const store = useAppStore();
  const [seen, setSeen] = useState({ navToken, notch });
  const [busy, setBusy] = useState(true);
  // Ajustement pendant le rendu : l'attente est déjà relancée au rendu de la navigation.
  if (seen.navToken !== navToken || seen.notch !== notch) {
    setSeen({ navToken, notch });
    if (seen.navToken !== navToken || notch > 0) setBusy(true);
  }
  useEffect(() => {
    if (!busy) return;
    let id: ReturnType<typeof setTimeout>;
    const idle = (): void => {
      clearTimeout(id);
      id = setTimeout(() => setBusy(false), NAV_IDLE_MS);
    };
    const frame = session === null || video === null || presIdx === null ? null : { session, video, presIdx };
    if (frame === null || isPainted(store, frame)) {
      idle();
      return () => clearTimeout(id);
    }
    id = setTimeout(idle, NAV_PAINT_MAX_MS);
    const abandon = whenPainted(store, frame, idle);
    return () => {
      abandon();
      clearTimeout(id);
    };
  }, [busy, seen, store, session, video, presIdx]);
  return busy;
}

export interface ThumbnailRequestsInput {
  createRenderer: (events: ContextEvents) => SharedRenderer;
  session: SessionId | null;
  video: number | null;
  /** Images de la fenêtre montrée. */
  items: readonly FrameItem[];
  /** Hauteur de l'image d'une vignette. */
  imgH: number;
  /** Fenêtre en cours de lecture : les images montrées sont encore celles d'avant. */
  newWindow: boolean;
  /** Image courante du magasin (objet remplacé à chaque navigation). */
  navToken: object | null;
  /** Rang de l'image courante : ses vignettes attendent qu'elle soit peinte. */
  presIdx: number | null;
  /** Nombre de crans de molette de la portée courante. */
  notch: number;
}

export interface ThumbnailRequests {
  /**
   * Ticket de chaque image de l'ensemble appliqué ; tant qu'il n'est pas obtenu, ceux de l'ensemble
   * précédent de la même piste et de la même taille (ses images restent affichées), sinon `null`.
   */
  tickets: ReadonlyMap<number, number> | null;
  /** Issues des tickets, par `session:ticket`. */
  results: ReadonlyMap<string, ThumbResult>;
  /** Refus de l'ensemble demandé (jamais celui d'un ensemble périmé). */
  refused: EngineFailure | TransportFailure | null;
  rendererFailed: boolean;
  restorations: number;
  draw: (canvas: HTMLCanvasElement, r: Extract<FrameResult, { type: "ready" }>) => boolean;
}

export function useThumbnailRequests(o: ThumbnailRequestsInput): ThumbnailRequests {
  const { createRenderer, session, video, items, imgH, newWindow, navToken, presIdx, notch } = o;
  const client = useClient();
  const navigating = useNavigating(navToken, notch, session, video, presIdx);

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
  // Pendant la lecture d'une nouvelle fenêtre, celle d'avant (déjà demandée, ou défilée et jamais
  // demandée) ne l'est pas.
  const applied = useSettled(thumbsKey, thumbsReq, navigating, newWindow);
  const appliedKey = applied?.key ?? null;
  const [tickets, setTickets] = useState<{ key: string; owner: string; byPres: Map<number, number> } | null>(null);
  const [thumbsFailed, setThumbsFailed] = useState<{ key: string; error: EngineFailure | TransportFailure } | null>(null);
  useEffect(() => {
    if (applied === null || applied.req === null) return;
    let live = true;
    const { key, req } = applied;
    const pres = req.pres_idx;
    client.answer("request_thumbnails", req).then(
      (th) => {
        if (!live) return;
        const byPres = new Map<number, number>();
        th.tickets.forEach((ticket, i) => {
          const p = pres[i];
          if (p !== undefined) byPres.set(p, ticket);
        });
        setTickets({ key, owner: `${req.session}:${req.video}:${req.out_width}x${req.out_height}`, byPres });
      },
      (e: unknown) => {
        // Vignettes refusées : chaque carte voulue dit la raison (index et type restent affichés).
        if (!live) return;
        setThumbsFailed({ key, error: asFailure(e) });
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
  const currentTickets = tickets !== null && tickets.key === appliedKey ? tickets.byPres : null;
  // Pendant la demande d'un nouvel ensemble, les images de l'ensemble précédent (même piste, même
  // taille) restent affichées : une image gardée d'un ensemble à l'autre n'est ni effacée ni
  // redessinée (M7, Tâche 5b : 10 dessins de plus à chaque pas).
  const sized = owner === null ? null : `${owner}:${out.width}x${out.height}`;
  const shownTickets = currentTickets ?? (tickets !== null && tickets.owner === sized ? tickets.byPres : null);
  // Octets lus seulement au repos de la navigation, ensemble courant connu : l'issue d'une vignette
  // arrivée pendant un pas attend, et ni la lecture de ses octets ni son dessin ne prennent rien
  // au pas (M7, Tâche 5b). Une vignette sortie de l'ensemble entre-temps n'est jamais lue. Les
  // images déjà lues restent affichées.
  const gate = useRef<{ open: boolean; keep: Set<number> | null; waiters: Map<number, (go: boolean) => void> }>({
    open: false,
    keep: null,
    waiters: new Map(),
  });
  // Mise à jour au commit (effet de mise en page) : aucune réponse ne passe entre le rendu d'un pas
  // et la fermeture de la porte.
  useLayoutEffect(() => {
    const g = gate.current;
    g.open = !navigating && currentTickets !== null;
    g.keep = currentTickets === null ? g.keep : new Set(currentTickets.values());
    for (const [ticket, w] of [...g.waiters]) {
      if (currentTickets !== null && !g.keep?.has(ticket)) w(false);
      else if (g.open) w(true);
      else continue;
      g.waiters.delete(ticket);
    }
  }, [navigating, currentTickets]);
  // Démontage : plus rien n'attend, rien n'est lu.
  useEffect(() => {
    const g = gate.current;
    return () => {
      for (const w of g.waiters.values()) w(false);
      g.waiters.clear();
    };
  }, []);
  const whenIdle = useCallback((ticket: number): Promise<boolean> => {
    const g = gate.current;
    if (g.keep !== null && !g.keep.has(ticket)) return Promise.resolve(false);
    if (g.open) return Promise.resolve(true);
    return new Promise((resolve) => g.waiters.set(ticket, resolve));
  }, []);
  useEffect(() => {
    if (currentTickets === null || session === null) return;
    const keep = new Set([...currentTickets.values()].map((tk) => `${session}:${tk}`));
    for (const k of [...asked.current]) if (!keep.has(k)) asked.current.delete(k);
    for (const ticket of currentTickets.values()) {
      const k = `${session}:${ticket}`;
      if (asked.current.has(k)) continue;
      asked.current.add(k);
      feed.fetch(session, ticket, () => whenIdle(ticket)).then(
        (r) => {
          if (!asked.current.has(k) || gate.current.keep?.has(ticket) === false) return;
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
  }, [feed, currentTickets, session, owner, whenIdle]);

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

  const refused = thumbsFailed !== null && thumbsFailed.key === appliedKey && appliedKey === thumbsKey ? thumbsFailed.error : null;
  return { tickets: shownTickets, results, refused, rendererFailed, restorations, draw };
}
