// Défilement de la barre des vignettes à la molette (NAV.THUMB.04) : décalage de la fenêtre par
// rapport à sa position centrée, remis à zéro à toute navigation (même vers l'image courante), à
// tout changement de mode ou de piste ; écouteur `wheel` non passif ; vignettes demandées 150 ms
// après le dernier cran.
import { MAX_WINDOW, type NavMode, type SessionId } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { isAbort } from "../../api/errors";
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
  /** Vrai de chaque cran jusqu'à 150 ms après le dernier : les vignettes attendent. */
  wheeled: boolean;
  /** Retour à la fenêtre centrée, sans changer d'image. */
  recenter(): void;
}

/** Position atteinte depuis le début centré `base` (fenêtres de `count` images). */
interface Reached {
  scope: string;
  base: number;
  count: number;
  offset: number;
  start: number;
}

export interface WindowScrollInput {
  rootRef: RefObject<HTMLElement | null>;
  listRef: RefObject<HTMLElement | null>;
  session: SessionId | null;
  video: number | null;
  mode: NavMode;
  presIdx: number | null;
  /**
   * Image courante du magasin (objet remplacé à chaque navigation, même vers la même image) :
   * « Aller à » l'image courante, ou un message du rapport sur elle, recentre aussi.
   */
  navToken: object | null;
  count: number;
  published: number;
  /** Début de la fenêtre centrée (`useWindowStart`). */
  base: number | null;
}

/**
 * Fenêtre décalée à la molette. En mode « toutes », le décalage se compte en images, borné aux
 * images publiées. Dans les autres modes : vers l'avant, une lecture de `frames_window` plus longue
 * donne les débuts suivants, sans en prendre un dont la fenêtre ne serait plus pleine (sauf s'il
 * n'y a pas `count` images du mode en tout : elles restent toutes montrées) ; vers l'arrière,
 * `nav_targets` (`prev`) pas à pas, arrêt au début. Le décalage est ramené aux pas faits. Une
 * marche en cours est abandonnée pour la plus récente intention ; la fenêtre déjà atteinte reste
 * affichée pendant la marche.
 */
export function useWindowScroll(o: WindowScrollInput): WindowScroll {
  const { rootRef, listRef, session, video, mode, presIdx, navToken, count, published, base } = o;
  const client = useClient();
  // Génération de navigation : chaque nouvel objet « image courante » recentre.
  const [nav, setNav] = useState({ token: navToken, gen: 0 });
  if (nav.token !== navToken) setNav({ token: navToken, gen: nav.gen + 1 });
  const scope = `${session}:${video}:${mode}:${presIdx}:${nav.gen}`;
  const [scroll, setScroll] = useState({ scope, offset: 0, wheel: false, notch: 0 });
  // Autre portée : le décalage est oublié (revenir au mode d'avant ne retrouve pas son défilement).
  if (scroll.scope !== scope) setScroll({ scope, offset: 0, wheel: false, notch: 0 });
  const mine = scroll.scope === scope;
  const offset = mine ? scroll.offset : 0;
  const wheeled = mine && scroll.wheel;
  const notch = mine ? scroll.notch : 0;

  // Fin de l'attente des vignettes : 150 ms après le dernier cran.
  useEffect(() => {
    if (!wheeled) return;
    const id = setTimeout(
      () => setScroll((s) => (s.scope === scope && s.notch === notch ? { ...s, wheel: false } : s)),
      WHEEL_SETTLE_MS,
    );
    return () => clearTimeout(id);
  }, [wheeled, notch, scope]);

  // Molette : écouteur natif non passif (jamais transmise à la page), relu à chaque rendu.
  const acc = useRef({ scope, px: 0 });
  const onWheel = useRef<(e: WheelEvent) => void>(() => undefined);
  useLayoutEffect(() => {
    onWheel.current = (e: WheelEvent): void => {
      e.preventDefault();
      const card = listRef.current?.querySelector<HTMLElement>('[data-testid="thumb"]');
      const measured = card === null || card === undefined ? 0 : card.getBoundingClientRect().width;
      // Reste du pavé tactile oublié à tout changement d'image, de mode ou de piste.
      const kept = acc.current.scope === scope ? acc.current.px : 0;
      const r = wheelSteps(kept, e, measured > 0 ? measured + THUMB_GAP : FALLBACK_THUMB_WIDTH);
      acc.current = { scope, px: r.acc };
      if (r.steps === 0 || session === null || video === null || presIdx === null) return;
      setScroll((prev) => {
        const same = prev.scope === scope;
        const from = same ? prev.offset : 0;
        // Mode « toutes » : décalage borné ici, pour qu'un cran en arrière se voie aussitôt au bout.
        const next =
          mode === "all"
            ? allStart(presIdx, from + r.steps, count, published) - windowStart(presIdx, count, published)
            : from + r.steps;
        return { scope, offset: next, wheel: true, notch: (same ? prev.notch : 0) + 1 };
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
    const origin: Reached = { scope, base, count, offset: 0, start: base };
    const known = reached.current;
    const from =
      known !== null &&
      known.scope === scope &&
      known.base === base &&
      known.count === count &&
      Math.abs(known.offset - offset) < Math.abs(offset)
        ? known
        : origin;
    if (from.offset === offset) {
      setShown(from);
      return;
    }
    let live = true;
    const ctrl = new AbortController();
    const step = (at: Reached): void => {
      // Position juste, même pour une marche abandonnée : point de départ de la suivante.
      reached.current = at;
      if (live) setShown(at);
    };
    void (async () => {
      let at = from;
      if (offset > from.offset) {
        // Vers l'avant : les images du mode qui suivent, en une lecture.
        const k = Math.min(offset - from.offset, MAX_WINDOW - count);
        const w = await client.query(
          "frames_window",
          { session, video, mode, pres_idx: from.start, count: Math.min(count + k, MAX_WINDOW) },
          { signal: ctrl.signal },
        );
        // Le début lui-même en tête (image du mode) ou non (image courante hors du mode).
        const skip = w.items[0]?.pres_idx === from.start ? 1 : 0;
        const j = Math.max(0, Math.min(k, w.items.length - count + 1 - skip));
        const s = w.items[j - 1 + skip];
        if (j > 0 && s !== undefined) {
          at = { ...from, offset: from.offset + j, start: s.pres_idx };
          step(at);
        }
      } else {
        while (at.offset > offset) {
          const t = await client.answer("nav_targets", { session, video, mode, pres_idx: at.start });
          if (t.prev.type !== "frame") break;
          at = { ...at, offset: at.offset - 1, start: t.prev.pres_idx };
          step(at);
          // Marche abandonnée : pas de requête de plus (le pas reçu reste noté ci-dessus).
          if (!live) break;
        }
      }
      // Bout atteint : le décalage est ramené aux pas faits.
      const done = at.offset;
      if (live && done !== offset) setScroll((s) => (s.scope === scope ? { ...s, offset: done } : s));
    })().catch((e: unknown) => {
      if (isAbort(e)) return;
      // Marche impossible : le décalage revient à la dernière position atteinte.
      const r = reached.current;
      const back = r !== null && r.scope === scope && r.base === base && r.count === count ? r.offset : 0;
      if (live) setScroll((s) => (s.scope === scope ? { ...s, offset: back } : s));
    });
    return () => {
      live = false;
      ctrl.abort();
    };
  }, [client, walking, scope, base, count, offset, session, video, mode]);

  let start: number | null;
  if (presIdx === null) start = null;
  else if (mode === "all") start = allStart(presIdx, offset, count, published);
  else if (base === null || offset === 0) start = base;
  else start = shown !== null && shown.scope === scope && shown.base === base && shown.count === count ? shown.start : base;

  return {
    start,
    offset,
    wheeled,
    recenter: () => setScroll((s) => ({ scope, offset: 0, wheel: false, notch: s.scope === scope ? s.notch : 0 })),
  };
}

/**
 * Demande appliquée : celle du rendu (`key` la désigne), aussitôt ; gardée telle quelle tant que
 * `defer` (attente après la molette) ou `hold` (nouvelle fenêtre en cours de lecture : la demande du
 * rendu est celle de la fenêtre précédente).
 */
export function useSettled<T>(key: string | null, req: T, defer: boolean, hold: boolean): { key: string; req: T } | null {
  const [settled, setSettled] = useState<{ key: string; req: T } | null>(key === null ? null : { key, req });
  // Ajustement pendant le rendu : React refait aussitôt le rendu avec la nouvelle valeur.
  if (!defer && !hold && (settled?.key ?? null) !== key) setSettled(key === null ? null : { key, req });
  return settled;
}
