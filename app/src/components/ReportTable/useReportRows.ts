// Lignes du rapport lues par pages (`report_page`, `from: row`, `MAX_PAGE` au plus) pour les rangs
// visibles de chaque segment (rapport entier, ou messages d'un groupe). Une page qui n'est plus
// visible pendant son chargement est abandonnée (sa requête annulée, sa réponse ignorée) : pendant un
// défilement rapide, seules les pages de la dernière position s'appliquent. Les pages lues sont
// gardées (nombre borné) pour la session et les analyses courantes ; une réponse d'une session
// remplacée n'est jamais montrée.
import { MAX_PAGE, type ReportFilter, type ReportRow, type SessionId } from "@contract";
import { useEffect, useMemo, useRef, useState } from "react";
import { EngineFailure, TransportFailure, isAbort } from "../../api/errors";
import { useClient } from "../../store/context";
import type { Failure } from "../EmptyState/EmptyState";
import { pagesFor } from "./pages";

/** Suite de lignes sous un filtre : le rapport entier, ou les messages d'un groupe. */
export interface Segment {
  /** Clé stable du segment (son filtre). */
  key: string;
  filter: ReportFilter;
  /** Lignes du segment. */
  count: number;
}

/** Rangs voulus d'un segment (inclus). */
export interface WantedRows {
  seg: Segment;
  first: number;
  last: number;
}

/** Pages gardées au plus (500 lignes chacune), en plus de celles qui sont visibles. */
const KEPT_PAGES = 32;

interface Page {
  /** Lignes attendues quand elle a été demandée (la dernière page grandit avec le rapport). */
  expect: number;
  rows: ReportRow[];
}

interface PageReq {
  base: string;
  seg: Segment;
  from: number;
  expect: number;
}

/** Pages lues et pages en échec d'une session et de ses analyses (`owner`). */
interface Pages {
  owner: string | null;
  read: ReadonlyMap<string, Page>;
  failed: ReadonlyMap<string, Failure>;
}

const NONE: Pages = { owner: null, read: new Map(), failed: new Map() };

/** Clé d'une page : premier rang dans le segment. */
function pageKey(seg: Segment, from: number): string {
  return JSON.stringify([seg.key, from]);
}

function asFailure(e: unknown): Failure {
  return e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
}

export interface ReportRows {
  /** Ligne `row` du segment, si sa page est lue. */
  row(seg: Segment, row: number): ReportRow | undefined;
  /** Échec de lecture d'une page voulue (les autres pages restent affichées). */
  error: Failure | null;
  /** Relance les pages en échec. */
  retry(): void;
}

export function useReportRows(session: SessionId | null, runs: string, wanted: readonly WantedRows[]): ReportRows {
  const client = useClient();
  const owner = session === null ? null : JSON.stringify([session, runs]);
  const [state, setState] = useState<Pages>(() => ({ ...NONE, owner }));
  // Une autre session ou d'autres analyses : l'ancien état est oublié dès ce rendu, et une réponse
  // tardive de l'ancien propriétaire ne s'applique plus (`settle` compare le propriétaire).
  if (state.owner !== owner) setState({ ...NONE, owner });
  const pages = state.owner === owner ? state : NONE;
  // Lectures en cours. Une lecture réglée y reste jusqu'au rendu qui montre son résultat : la mise à
  // jour d'état et la sortie de cette liste ne sont pas simultanées, et un rendu entre les deux
  // relancerait la même page.
  const inflight = useRef(new Map<string, { ctrl: AbortController; expect: number; owner: string; settled: boolean }>());

  // Pages voulues : celles des rangs visibles de chaque segment, à jour (lignes attendues). Mêmes
  // rangs (même JSON) : mêmes pages, sans nouvelle lecture.
  const wantedKey = JSON.stringify(wanted);
  const reqs = useMemo(() => {
    const out: PageReq[] = [];
    for (const w of JSON.parse(wantedKey) as WantedRows[]) {
      const last = Math.min(w.last, w.seg.count - 1);
      for (const p of pagesFor(Math.max(0, w.first), last)) {
        const expect = Math.min(p.limit, w.seg.count - p.from);
        out.push({ base: pageKey(w.seg, p.from), seg: w.seg, from: p.from, expect });
      }
    }
    return out;
  }, [wantedKey]);

  useEffect(() => {
    if (session === null || owner === null) return;
    const want = new Map(reqs.map((r) => [r.base, r]));
    // Pages d'une autre session, plus visibles, ou demandées pour moins de lignes : abandonnées.
    // Une page en cours pour moins de lignes (le rapport a grandi) n'est pas abandonnée : elle
    // finit, puis est relue (sinon, pendant une analyse, la dernière page, relancée à chaque
    // compteur, n'arriverait jamais).
    for (const [base, f] of inflight.current) {
      if (f.owner !== owner || !want.has(base)) {
        f.ctrl.abort();
        inflight.current.delete(base);
      } else if (f.settled && (pages.read.has(base) || pages.failed.has(base))) {
        inflight.current.delete(base);
      }
    }
    for (const r of reqs) {
      const have = pages.read.get(r.base);
      if ((have !== undefined && have.expect >= r.expect) || inflight.current.has(r.base) || pages.failed.has(r.base)) {
        continue;
      }
      const ctrl = new AbortController();
      const entry = { ctrl, expect: r.expect, owner, settled: false };
      inflight.current.set(r.base, entry);
      const settle = (update: (p: Pages) => Pages): void => {
        if (ctrl.signal.aborted) return;
        entry.settled = true;
        setState((prev) => (prev.owner === owner ? update(prev) : prev));
      };
      client
        .query(
          "report_page",
          { session, filter: r.seg.filter, from: { type: "row", row: r.from }, limit: r.expect },
          { signal: ctrl.signal },
        )
        .then(
          (page) =>
            settle((prev) => {
              const read = new Map(prev.read);
              read.delete(r.base);
              // Page courte alors que le moteur a d'autres lignes : gardée pour ce qu'elle
              // contient, donc relue (jamais tenue pour complète).
              const short = page.rows.length < r.expect && r.from + page.rows.length < page.total;
              read.set(r.base, { expect: short ? page.rows.length : r.expect, rows: page.rows });
              // Pages les plus anciennes oubliées, hors pages voulues.
              for (const k of read.keys()) {
                if (read.size <= KEPT_PAGES + want.size) break;
                if (!want.has(k)) read.delete(k);
              }
              return { ...prev, read };
            }),
          (e: unknown) => {
            if (isAbort(e)) return;
            settle((prev) => ({ ...prev, failed: new Map(prev.failed).set(r.base, asFailure(e)) }));
          },
        );
    }
  }, [client, session, owner, reqs, pages]);

  // Démontage : toutes les lectures en cours abandonnées.
  useEffect(() => {
    const running = inflight.current;
    return () => {
      for (const f of running.values()) f.ctrl.abort();
      running.clear();
    };
  }, []);

  let error: Failure | null = null;
  for (const r of reqs) {
    const f = pages.failed.get(r.base);
    if (f !== undefined) {
      error = f;
      break;
    }
  }
  return {
    row(seg, row) {
      const from = Math.floor(row / MAX_PAGE) * MAX_PAGE;
      return pages.read.get(pageKey(seg, from))?.rows[row - from];
    },
    error,
    retry() {
      // Lectures réglées (en échec) encore en vol : retirées, sinon elles ne seraient jamais relues.
      for (const [base, f] of inflight.current) if (f.settled) inflight.current.delete(base);
      setState((prev) => ({ ...prev, failed: new Map() }));
    },
  };
}
