// Messages d'erreur et d'avertissement du rapport, pour la barre de position (repères, NAV.BAR.01)
// et la navigation d'erreur en erreur (F8 / Maj+F8, NAV.ERR.01). Lus par pages (`report_page`,
// filtre de gravité) et relus quand les compteurs du rapport changent (`report_counts`).
import { MAX_PAGE, type ReportCounts, type ReportPage, type ReportRow, type SessionId } from "@contract";
import { useEffect, useState } from "react";
import { EngineFailure, TransportFailure, isAbort } from "../../api/errors";
import { useClient } from "../../store/context";

/** Pages lues au plus (repères et F8 au-delà : non vus ; noté dans docs/12). */
const MAX_PAGES = 40;

/**
 * Message à atteindre depuis l'image `presIdx` de la piste `video` : celui de l'image suivante
 * (`dir` 1) ou précédente (−1) qui porte un message, en ordre de présentation ; parmi les messages
 * d'une même image, le plus ancien. `null` s'il n'y en a pas.
 */
export function nextIssue(rows: readonly ReportRow[], video: number, presIdx: number, dir: 1 | -1): ReportRow | null {
  let best: ReportRow | null = null;
  let bestPres = 0;
  for (const r of rows) {
    const p = r.frame?.pres_idx;
    if (r.frame === null || r.frame.video !== video || p === null || p === undefined) continue;
    if (dir === 1 ? p <= presIdx : p >= presIdx) continue;
    const better =
      best === null || (dir === 1 ? p < bestPres : p > bestPres) || (p === bestPres && r.seq < best.seq);
    if (better) {
      best = r;
      bestPres = p;
    }
  }
  return best;
}

/** Gravité la plus haute des messages de chaque image de la piste `video` (LED des vignettes). */
export function issuesByFrame(rows: readonly ReportRow[], video: number): Map<number, "error" | "warning"> {
  const out = new Map<number, "error" | "warning">();
  for (const r of rows) {
    const p = r.frame?.pres_idx;
    if (r.frame === null || r.frame.video !== video || p === null || p === undefined) continue;
    if (r.severity === "error") out.set(p, "error");
    else if (r.severity === "warning" && !out.has(p)) out.set(p, "warning");
  }
  return out;
}

/** Clé des compteurs : les messages se relisent quand elle change. */
function countsKey(c: ReportCounts | null): string {
  return c === null ? "none" : `${c.errors}:${c.warnings}:${c.runs.join(",")}`;
}

/** Messages lus, et l'échec de la dernière lecture (les derniers messages lus restent). */
export interface Issues {
  rows: ReportRow[];
  error: EngineFailure | TransportFailure | null;
}

/** Erreurs et avertissements de la session (aucun sans session, ou tant que rien n'est lu). */
export function useIssues(session: SessionId | null, counts: ReportCounts | null): Issues {
  const client = useClient();
  const [loaded, setLoaded] = useState<{ session: SessionId; rows: ReportRow[] } | null>(null);
  const [failed, setFailed] = useState<{ session: SessionId; key: string; error: EngineFailure | TransportFailure } | null>(
    null,
  );
  const key = countsKey(counts);
  useEffect(() => {
    if (session === null) return;
    const ctrl = new AbortController();
    const filter = { severities: ["error" as const, "warning" as const] };
    void (async () => {
      const rows: ReportRow[] = [];
      let from: { type: "start" } | { type: "after"; seq: number } = { type: "start" };
      for (let page = 0; page < MAX_PAGES; page++) {
        const p: ReportPage = await client.query("report_page", { session, filter, from, limit: MAX_PAGE }, { signal: ctrl.signal });
        rows.push(...p.rows);
        const last = p.rows.at(-1);
        if (last === undefined || p.rows.length < MAX_PAGE) break;
        from = { type: "after", seq: last.seq };
      }
      if (ctrl.signal.aborted) return;
      setLoaded({ session, rows });
      setFailed(null);
    })().catch((e: unknown) => {
      // Lecture abandonnée (nouveaux compteurs) : rien à dire ; impossible : signalée par la barre.
      if (isAbort(e) || ctrl.signal.aborted) return;
      const error =
        e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
      setFailed({ session, key, error });
    });
    return () => ctrl.abort();
  }, [client, session, key]);
  return {
    rows: loaded !== null && loaded.session === session ? loaded.rows : [],
    error: failed !== null && failed.session === session && failed.key === key ? failed.error : null,
  };
}
