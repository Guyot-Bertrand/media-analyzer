// « Voir dans le rapport » (image non décodable) : un message rendu par le moteur pour l'image
// (`report_of_frame`) est demandé au rapport, qui le sélectionne. La demande est une navigation
// asynchrone vers un message : `beginNavigation` (la dernière gagne ; abandonnée si l'image courante
// ou la session change avant qu'elle aboutisse). Le rapport replié est rouvert.
//
// Rang du message dans la liste du rapport : les lignes sont rangées par `seq` croissant sous un
// filtre ; le rang est cherché par dichotomie sur des lectures d'une ligne (`report_page`,
// `from: row`), une seule page quand la liste tient dans une page.
//
// Filtre par ligne de manifeste (`filterReportByLine`) : posé par la vue Manifeste, lu par le rapport.
import { MAX_PAGE, type ManifestPos, type ReportFilter, type ReportRow, type SessionId } from "@contract";
import type { StoreApi } from "zustand";
import type { EngineClient } from "../../api/client";
import type { AppState } from "../../store/app";
import { beginNavigation } from "../../store/goto";
import { NARROW_WIDTH, defaultHidden } from "../AppShell/layout";

const SEVERITY_RANK = { error: 0, warning: 1, info: 2 } as const;

/** Message de l'image à montrer : le plus grave, puis le plus ancien ; `null` sans message. */
export function messageToReveal(rows: readonly ReportRow[]): ReportRow | null {
  let best: ReportRow | null = null;
  for (const r of rows) {
    if (best === null || SEVERITY_RANK[r.severity] < SEVERITY_RANK[best.severity] || (r.severity === best.severity && r.seq < best.seq)) {
      best = r;
    }
  }
  return best;
}

/** Rouvre le rapport s'il est replié. */
function showReport(store: StoreApi<AppState>): void {
  const s = store.getState();
  const hidden = s.prefs.hidden ?? defaultHidden(window.innerWidth < NARROW_WIDTH);
  if (hidden.report) s.updatePrefs({ hidden: { ...hidden, report: false } });
}

/** Numéro de la dernière pose du filtre par ligne, croissant pour toute la vie de l'application. */
let lineNonce = 0;

/**
 * Filtre le rapport sur la ligne `pos` d'une playlist du manifeste (compteur de la marge de la vue
 * Manifeste, UI.MANIFEST.01) : critère `manifest` du moteur, pastille retirable dans le rapport, les
 * autres filtres de l'écran levés ; le rapport replié est rouvert.
 */
export function filterReportByLine(store: StoreApi<AppState>, pos: ManifestPos): void {
  const s = store.getState();
  if (s.sessionId === null) return;
  // Jamais remis à zéro (un retrait du filtre ne fait pas reprendre une valeur déjà vue).
  lineNonce += 1;
  store.setState({ reportLine: { pos, nonce: lineNonce } });
  showReport(store);
}

/** Demande au rapport de sélectionner `row` ; le rapport replié est rouvert. */
export function revealInReport(store: StoreApi<AppState>, row: ReportRow): void {
  const s = store.getState();
  if (s.sessionId === null) return;
  const holds = beginNavigation(store);
  store.setState({ reportReveal: { session: s.sessionId, seq: row.seq, id: row.description.id, pid: row.pid, holds } });
  showReport(store);
}

/**
 * Sélectionne dans le rapport le message `seq` (« Message » de la fiche) ; rend faux s'il n'y est plus.
 * Rejette l'échec de la lecture.
 */
export async function revealSeq(client: Pick<EngineClient, "query">, store: StoreApi<AppState>, session: SessionId, seq: number): Promise<boolean> {
  const holds = beginNavigation(store);
  const from = seq === 0 ? ({ type: "start" } as const) : ({ type: "after", seq: seq - 1 } as const);
  const page = await client.query("report_page", { session, filter: {}, from, limit: 1 });
  if (!holds()) return true;
  const row = page.rows[0];
  if (row?.seq !== seq) return false;
  revealInReport(store, row);
  return true;
}

/**
 * Sélectionne dans le rapport le message d'une faute de syntaxe de l'image `decodeIdx` : le premier dont
 * l'identifiant est dans `ids` ; rend faux s'il n'y est pas. Rejette l'échec de la lecture.
 */
export async function revealFault(
  client: Pick<EngineClient, "query">,
  store: StoreApi<AppState>,
  session: SessionId,
  at: { video: number; decodeIdx: number; ids: readonly string[] },
): Promise<boolean> {
  const holds = beginNavigation(store);
  const of = await client.query("report_of_frame", { session, video: at.video, decode_idx: at.decodeIdx, limit: MAX_PAGE });
  if (!holds()) return true;
  const row = of.rows.find((r) => at.ids.includes(r.description.id));
  if (row === undefined) return false;
  revealInReport(store, row);
  return true;
}

/**
 * Rang du message `seq` parmi les `count` lignes de `filter` (par `seq` croissant) ; `null` s'il n'y
 * est pas (filtré, ou plus dans les analyses courantes).
 */
export async function rankOf(
  client: Pick<EngineClient, "query">,
  session: SessionId,
  filter: ReportFilter,
  count: number,
  seq: number,
  signal?: AbortSignal,
): Promise<number | null> {
  if (count <= 0) return null;
  const opts = signal === undefined ? {} : { signal };
  const read = (row: number, limit: number): Promise<ReportRow[]> =>
    client.query("report_page", { session, filter, from: { type: "row", row }, limit }, opts).then((p) => p.rows);
  if (count <= MAX_PAGE) {
    const i = (await read(0, count)).findIndex((r) => r.seq === seq);
    return i < 0 ? null : i;
  }
  // Premier rang dont le `seq` atteint celui cherché.
  let lo = 0;
  let hi = count - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    const at = (await read(mid, 1))[0];
    if (at === undefined) {
      hi = mid;
    } else if (at.seq < seq) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return (await read(lo, 1))[0]?.seq === seq ? lo : null;
}
