// « Voir dans Timing » d'un message du rapport (UI.TIMING.07) : l'onglet s'ouvre centré sur le défaut du message, choisi.
import type { ReportRow, SessionId } from "@contract";
import type { StoreApi } from "zustand";
import type { EngineClient } from "../../api/client";
import type { AppState, EpisodeRef } from "../../store/app";
import { goToFrame } from "../../store/goto";

/** Le message vient d'une analyse que l'onglet Timing montre. */
export const isTiming = (r: ReportRow): boolean => r.family === "video" && (r.sub_family === "timing" || r.sub_family === "buffer");

/**
 * Ouvre l'onglet Timing sur le défaut de `row`. Un message sans défaut listé (constat, ou défaut au-delà de ceux que
 * la vue liste) y mène à son image, que la fenêtre suit ; faux : sans image non plus, rien ne le situe. Rejette l'échec de
 * la lecture.
 */
export async function seeInTiming(client: Pick<EngineClient, "query">, store: StoreApi<AppState>, session: SessionId, row: ReportRow): Promise<boolean> {
  const { selection, current } = store.getState();
  // Un flux audio choisi dans l'arbre laisse la sélection sans vidéo.
  const video = row.frame?.video ?? selection.video ?? current?.video;
  if (video === undefined) return false;
  const { episodes } = await client.query("timing_view", { session, video });
  if (store.getState().sessionId !== session) return true;
  const at = episodes.findIndex((e) => e.message === row.seq);
  const found = episodes[at];
  let episode: EpisodeRef | null = null;
  if (found !== undefined) {
    // Un défaut par CPB : même règle et même première image, le rang les distingue.
    const nth = episodes.slice(0, at).filter((e) => e.id === found.id && e.first_idx === found.first_idx).length;
    episode = { id: found.id, first_idx: found.first_idx, ...(nth === 0 ? {} : { nth }) };
  }
  store.getState().openTiming({ video, episode });
  const pres = row.frame?.pres_idx ?? null;
  if (episode === null && pres !== null) goToFrame(store.getState(), pres, video);
  return episode !== null || pres !== null;
}
