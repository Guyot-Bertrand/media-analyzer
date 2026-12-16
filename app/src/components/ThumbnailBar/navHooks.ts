// Lectures de la barre des vignettes : largeur suivie, cibles des boutons (`nav_targets`) et première
// image de la fenêtre centrée.
import type { NavMode, NavTargets, SessionId } from "@contract";
import { useEffect, useLayoutEffect, useState, type RefObject } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useClient } from "../../store/context";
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
