// Messages d'erreur et d'avertissement du rapport, pour la barre de position (repères, NAV.BAR.01)
// et la navigation d'erreur en erreur (F8 / Maj+F8, NAV.ERR.01). Lus par pages (`report_page`,
// filtre de gravité) et relus quand les compteurs du rapport changent (`report_counts`).
import { MAX_PAGE, type ReportCounts, type ReportPage, type ReportRow, type SessionId } from "@contract";
import { useEffect, useRef, useState } from "react";
import { EngineFailure, TransportFailure, isAbort } from "../../api/errors";
import { useClient } from "../../store/context";

/** Messages lus au plus (au-delà : ni repère ni F8, et la barre le dit ; noté dans docs/12). */
export const MAX_ISSUES = 20_000;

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

/** Messages lus, l'échec de la dernière lecture (les derniers messages lus restent) et la coupe. */
export interface Issues {
  rows: ReportRow[];
  error: EngineFailure | TransportFailure | null;
  /** Plus de messages que `MAX_ISSUES` : ceux d'au-delà ne sont pas lus (ni repère, ni F8). */
  truncated: boolean;
  /** Lecture pas encore finie pour les compteurs courants : `rows` peut être incomplet. */
  pending: boolean;
}

/** Messages lus d'une session, pour les analyses `runs`, jusqu'aux compteurs `key` si `complete`. */
interface Loaded {
  session: SessionId;
  runs: string;
  key: string;
  rows: ReportRow[];
  truncated: boolean;
  complete: boolean;
}

/**
 * Erreurs et avertissements de la session (aucun sans session, ou tant que rien n'est lu). Quand
 * les compteurs du rapport changent, la lecture reprend après le dernier message lu, même par une
 * lecture interrompue (les messages arrivent par `seq` croissant) ; elle repart du début si les
 * analyses comptées changent. Chaque page lue est rendue aussitôt.
 */
export function useIssues(session: SessionId | null, counts: ReportCounts | null): Issues {
  const client = useClient();
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [failed, setFailed] = useState<{ session: SessionId; key: string; error: EngineFailure | TransportFailure } | null>(
    null,
  );
  // Messages déjà lus (lecture finie ou interrompue), d'où l'effet suivant reprend.
  const acc = useRef<Loaded | null>(null);
  const runs = counts === null ? "none" : counts.runs.join(",");
  const key = counts === null ? "none" : `${counts.errors}:${counts.warnings}:${runs}`;
  const counted = counts === null ? null : counts.errors + counts.warnings;
  useEffect(() => {
    if (session === null) return;
    const ctrl = new AbortController();
    const filter = { severities: ["error" as const, "warning" as const] };
    const prev = acc.current;
    const base = prev !== null && prev.session === session && prev.runs === runs ? prev : null;
    const publish = (rows: ReportRow[], truncated: boolean, complete: boolean): void => {
      const next: Loaded = { session, runs, key, rows, truncated, complete };
      acc.current = next;
      setLoaded(next);
    };
    if (base?.truncated === true) {
      publish(base.rows, true, true);
      return;
    }
    void (async () => {
      const rows: ReportRow[] = [...(base?.rows ?? [])];
      let truncated = false;
      for (;;) {
        const room = MAX_ISSUES - rows.length;
        if (room <= 0) {
          // Plein sans savoir s'il y a une suite : les compteurs le disent, sans requête.
          truncated = counted !== null && counted > rows.length;
          break;
        }
        const lastSeq = rows.at(-1)?.seq;
        const from: { type: "start" } | { type: "after"; seq: number } =
          lastSeq === undefined ? { type: "start" } : { type: "after", seq: lastSeq };
        const limit = Math.min(MAX_PAGE, room);
        const p: ReportPage = await client.query("report_page", { session, filter, from, limit }, { signal: ctrl.signal });
        if (ctrl.signal.aborted) return;
        rows.push(...p.rows);
        if (p.rows.length < limit) break;
        if (rows.length >= MAX_ISSUES) {
          truncated = p.total > rows.length;
          break;
        }
        // Page gardée même si la lecture est interrompue ensuite (compteurs rapides).
        publish([...rows], false, false);
      }
      publish(rows, truncated, true);
      setFailed(null);
    })().catch((e: unknown) => {
      // Lecture abandonnée (nouveaux compteurs) : rien à dire ; impossible : signalée par la barre.
      if (isAbort(e) || ctrl.signal.aborted) return;
      const error =
        e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
      setFailed({ session, key, error });
    });
    return () => ctrl.abort();
  }, [client, session, key, runs, counted]);
  const mine = loaded !== null && loaded.session === session ? loaded : null;
  const error = failed !== null && failed.session === session && failed.key === key ? failed.error : null;
  return {
    rows: mine?.rows ?? [],
    error,
    truncated: mine?.truncated ?? false,
    pending: session !== null && error === null && !(mine !== null && mine.key === key && mine.complete),
  };
}
