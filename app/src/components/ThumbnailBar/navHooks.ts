// Lectures de la barre des vignettes : largeur suivie, cibles des boutons (`nav_targets`), frappes
// de navigation gardées et première image de la fenêtre centrée.
import type { NavMode, NavTargets, SessionId } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { StoreApi } from "zustand";
import { EngineFailure, TransportFailure } from "../../api/errors";
import type { AppState } from "../../store/app";
import { useClient } from "../../store/context";
import { beginNavigation } from "../../store/goto";
import type { ButtonId } from "./NavButton";
import { windowStart } from "./thumbnails";

/** Taille d'un élément, suivie. */
export function useWidth(ref: RefObject<HTMLElement | null>): number {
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
export function useNavTargets(
  session: SessionId | null,
  video: number | null,
  mode: NavMode,
  presIdx: number | null,
): { targets: NavTargets | null; failed: boolean } {
  const client = useClient();
  const [tick, setTick] = useState(0);
  const [got, setGot] = useState<{ key: string; targets: NavTargets } | null>(null);
  // Image dont la dernière lecture des cibles a échoué (effacée à la lecture suivante réussie).
  const [failedKey, setFailedKey] = useState<string | null>(null);
  useEffect(() => client.onEvent((e) => e.type === "index_progress" && setTick((t) => t + 1)), [client]);
  const key = session === null || video === null || presIdx === null ? null : `${session}:${video}:${mode}:${presIdx}`;
  useEffect(() => {
    if (key === null || session === null || video === null || presIdx === null) return;
    let live = true;
    client.answer("nav_targets", { session, video, mode, pres_idx: presIdx }).then(
      (targets) => {
        if (!live) return;
        setGot({ key, targets });
        setFailedKey(null);
      },
      (e: unknown) => {
        // Cibles inconnues : les boutons restent inactifs (la vue dit l'échec de l'image) et les
        // frappes retenues sont abandonnées (`failed`).
        if (live) setFailedKey(key);
        if (live && !(e instanceof EngineFailure || e instanceof TransportFailure)) console.error("nav_targets failed", e);
      },
    );
    return () => {
      live = false;
    };
  }, [client, key, session, video, mode, presIdx, tick]);
  return { targets: got !== null && got.key === key ? got.targets : null, failed: failedKey !== null && failedKey === key };
}

/**
 * Première image de la fenêtre : centrée sur l'image courante en mode « toutes » ; dans les autres
 * modes, `half` images du mode en arrière (`nav_targets`, cible `prev`).
 */
export function useWindowStart(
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

/** Frappes de navigation retenues, avec de quoi dire si elles valent encore. */
interface Held {
  keys: ButtonId[];
  /** Vrai tant qu'aucune autre navigation ni changement d'image courante ou de session n'a eu lieu. */
  holds: () => boolean;
  mode: NavMode;
  session: SessionId | null;
}

/**
 * Frappes des raccourcis de navigation (flèches, Ctrl+flèches, Début, Fin). Une frappe distincte dont
 * la cible n'est pas encore connue (`targets` nul, ou déjà employées) est retenue et jouée dès que
 * les cibles de l'image courante arrivent, dans l'ordre, chacune depuis l'image atteinte par la
 * précédente ; une répétition automatique à ce moment-là est ignorée. Toute autre navigation, tout
 * changement de session ou de mode vide les frappes retenues (dernière action gagne, comme
 * `beginNavigation`).
 */
export function useHeldKeys(
  store: StoreApi<AppState>,
  session: SessionId | null,
  mode: NavMode,
  targets: NavTargets | null,
  failed: boolean,
  go: (presIdx: number) => void,
): { press(id: ButtonId, repeat: boolean): void } {
  const held = useRef<Held | null>(null);
  // Cibles déjà employées pour un pas : les suivantes attendent celles de l'image atteinte.
  const used = useRef<NavTargets | null>(null);

  const live = (): Held | null => {
    const h = held.current;
    if (h !== null && (!h.holds() || h.mode !== mode || h.session !== session)) held.current = null;
    return held.current;
  };
  const step = (t: NavTargets, id: ButtonId): boolean => {
    const target = t[id];
    // Pas vers l'image déjà courante (Début sur la première, Fin sur la dernière) : rien ne change,
    // les cibles restent celles de cette image et ne sont pas « employées ».
    if (target.type !== "frame" || target.pres_idx === store.getState().current?.presIdx) return false;
    used.current = t;
    go(target.pres_idx);
    return true;
  };
  const play = (t: NavTargets): void => {
    for (let h = live(); h !== null && h.keys.length > 0; h = live()) {
      const id = h.keys.shift();
      if (id !== undefined && step(t, id)) {
        // Les frappes suivantes partent de l'image atteinte.
        h.holds = beginNavigation(store);
        return;
      }
    }
    held.current = null;
  };

  useLayoutEffect(() => {
    if (targets !== null && targets !== used.current) play(targets);
  }, [targets]); // eslint-disable-line react-hooks/exhaustive-deps

  // Lecture des cibles échouée : les frappes retenues seraient jouées bien plus tard, à une lecture
  // réussie sans rapport avec elles ; elles sont abandonnées.
  useLayoutEffect(() => {
    if (failed) held.current = null;
  }, [failed]);

  const press = (id: ButtonId, repeat: boolean): void => {
    const known = targets !== null && targets !== used.current ? targets : null;
    if (known !== null && live() === null) {
      step(known, id);
      return;
    }
    // Cibles illisibles : la frappe ne serait jouée que par une lecture réussie bien plus tard.
    if (repeat || failed) return;
    const h = live();
    if (h === null) held.current = { keys: [id], holds: beginNavigation(store), mode, session };
    else h.keys.push(id);
    if (known !== null) play(known);
  };
  return { press };
}
