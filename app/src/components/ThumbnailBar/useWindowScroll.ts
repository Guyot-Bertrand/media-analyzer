// Défilement de la barre des vignettes à la molette (NAV.THUMB.04) : décalage de la fenêtre par
// rapport à sa position centrée, remis à zéro à tout changement d'image courante, de mode ou de
// piste ; écouteur `wheel` non passif ; vignettes demandées 150 ms après le dernier cran.
import type { NavMode, SessionId } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { useClient } from "../../store/context";
import { allStart, wheelSteps } from "./scroll";
import { windowStart } from "./thumbnails";

/** Attente des vignettes après le dernier cran de molette (spec 2026-12-15 §2). */
export const WHEEL_SETTLE_MS = 150;
/** Largeur supposée d'une vignette (écart compris) tant qu'aucune n'est mesurée. */
const FALLBACK_THUMB_WIDTH = 134;
/** Écart entre deux vignettes (`.thumbs`). */
const THUMB_GAP = 6;

export interface WindowScroll {
  /** Première image de la fenêtre affichée ; `null` tant qu'elle n'est pas connue. */
  start: number | null;
  /** Décalage voulu, en images du mode (0 : fenêtre centrée). */
  offset: number;
  /** Vrai si le dernier changement de fenêtre vient de la molette. */
  wheeled: boolean;
  /** Retour à la fenêtre centrée, sans changer d'image. */
  recenter(): void;
}

/** Position atteinte par une marche `nav_targets` depuis le début centré `base`. */
interface Reached {
  scope: string;
  base: number;
  offset: number;
  start: number;
}

/**
 * Fenêtre décalée à la molette. `base` : début de la fenêtre centrée (`useWindowStart`). En mode
 * « toutes », le décalage se compte en images, borné aux images publiées ; dans les autres modes,
 * `|offset|` pas `next` / `prev` depuis `base`, arrêt aux bouts (le décalage est ramené aux pas
 * faits). Une marche en cours est abandonnée pour la plus récente intention de défilement ; la
 * fenêtre déjà atteinte reste affichée pendant la marche.
 */
export function useWindowScroll(
  rootRef: RefObject<HTMLElement | null>,
  listRef: RefObject<HTMLElement | null>,
  session: SessionId | null,
  video: number | null,
  mode: NavMode,
  presIdx: number | null,
  count: number,
  published: number,
  base: number | null,
): WindowScroll {
  const client = useClient();
  const scope = `${session}:${video}:${mode}:${presIdx}`;
  const [scroll, setScroll] = useState<{ scope: string; offset: number; wheel: boolean }>({ scope, offset: 0, wheel: false });
  const mine = scroll.scope === scope;
  const offset = mine ? scroll.offset : 0;
  const wheeled = mine && scroll.wheel;

  // Molette : écouteur natif non passif (jamais transmise à la page), relu à chaque rendu.
  const acc = useRef(0);
  const onWheel = useRef<(e: WheelEvent) => void>(() => undefined);
  useLayoutEffect(() => {
    onWheel.current = (e: WheelEvent): void => {
      e.preventDefault();
      const card = listRef.current?.querySelector<HTMLElement>('[data-testid="thumb"]');
      const measured = card === null || card === undefined ? 0 : card.getBoundingClientRect().width;
      const r = wheelSteps(acc.current, e, measured > 0 ? measured + THUMB_GAP : FALLBACK_THUMB_WIDTH);
      acc.current = r.acc;
      if (r.steps === 0 || session === null || video === null || presIdx === null) return;
      setScroll((prev) => {
        const from = prev.scope === scope ? prev.offset : 0;
        // Mode « toutes » : décalage borné ici, pour qu'un cran en arrière se voie aussitôt au bout.
        const next =
          mode === "all"
            ? allStart(presIdx, from + r.steps, count, published) - windowStart(presIdx, count, published)
            : from + r.steps;
        return { scope, offset: next, wheel: true };
      });
    };
  });
  useEffect(() => {
    const el = rootRef.current;
    if (el === null) return;
    const listener = (e: WheelEvent): void => onWheel.current(e);
    el.addEventListener("wheel", listener, { passive: false });
    return () => el.removeEventListener("wheel", listener);
  }, [rootRef]);

  // Autres modes : marche depuis la position atteinte la plus proche de l'intention.
  const reached = useRef<Reached | null>(null);
  const [shown, setShown] = useState<Reached | null>(null);
  const walking = mode !== "all" && base !== null && offset !== 0;
  useEffect(() => {
    if (!walking || base === null || session === null || video === null) return;
    const known = reached.current;
    const from: Reached =
      known !== null && known.scope === scope && known.base === base && Math.abs(known.offset - offset) < Math.abs(offset)
        ? known
        : { scope, base, offset: 0, start: base };
    if (from.offset === offset) {
      setShown(from);
      return;
    }
    let live = true;
    const dir = Math.sign(offset - from.offset);
    void (async () => {
      let at = from;
      while (at.offset !== offset) {
        const t = await client.answer("nav_targets", { session, video, mode, pres_idx: at.start });
        const target = dir > 0 ? t.next : t.prev;
        if (target.type !== "frame") break;
        at = { scope, base, offset: at.offset + dir, start: target.pres_idx };
        // Position juste, même pour une marche abandonnée : point de départ de la suivante.
        reached.current = at;
        if (!live) return;
        setShown(at);
      }
      // Bout atteint : le décalage est ramené aux pas faits.
      const done = at.offset;
      if (live && done !== offset) setScroll((s) => (s.scope === scope ? { ...s, offset: done } : s));
    })().catch(() => {
      // Marche impossible : le décalage revient à la dernière position atteinte.
      const back = reached.current !== null && reached.current.scope === scope && reached.current.base === base ? reached.current.offset : 0;
      if (live) setScroll((s) => (s.scope === scope ? { ...s, offset: back } : s));
    });
    return () => {
      live = false;
    };
  }, [client, walking, scope, base, offset, session, video, mode]);

  let start: number | null;
  if (presIdx === null) start = null;
  else if (mode === "all") start = allStart(presIdx, offset, count, published);
  else if (base === null || offset === 0) start = base;
  else start = shown !== null && shown.scope === scope && shown.base === base ? shown.start : base;

  return {
    start,
    offset,
    wheeled,
    recenter: () => setScroll({ scope, offset: 0, wheel: false }),
  };
}

/**
 * `key` appliquée seulement `ms` après sa dernière valeur quand `defer` (une nouvelle valeur pendant
 * l'attente relance l'attente), aussitôt sinon ; gardée telle quelle tant que `hold` (fenêtre en
 * cours de lecture : la clé du rendu est celle de la fenêtre précédente).
 */
export function useSettledKey(key: string | null, defer: boolean, hold: boolean, ms: number): string | null {
  const [settled, setSettled] = useState(key);
  // Ni attente ni lecture : la valeur suit la clé (ajustement pendant le rendu, sans effet).
  const now = !defer && !hold;
  if (now && settled !== key) setSettled(key);
  useEffect(() => {
    if (!defer || hold) return;
    const id = setTimeout(() => setSettled(key), ms);
    return () => clearTimeout(id);
  }, [key, defer, hold, ms]);
  return now ? key : settled;
}
