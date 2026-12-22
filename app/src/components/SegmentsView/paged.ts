// Listes longues de l'onglet Segments (table des segments, événements) : pages de `PAGE` lignes
// lues à la demande pour les rangs visibles, la première toujours (elle donne le total). Faire
// défiler la liste charge la page suivante ; une page qui n'est plus visible pendant sa lecture est
// abandonnée. Les pages lues restent affichées pendant leur relecture (`version` changée : index,
// compteurs, structure), et une réponse d'un autre propriétaire (session, liste) n'est jamais
// montrée. Le nombre de pages gardées est borné.
import { useEffect, useRef, useState } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { useApp } from "../../store/context";
import type { Failure } from "../EmptyState/EmptyState";

/** Lignes d'une page lue au moteur. */
export const PAGE = 200;

/** Pages gardées au plus, en plus de celles qui sont visibles. */
const KEPT_PAGES = 24;

/** Page rendue par le moteur. */
export interface PageOf<R> {
  total: number;
  rows: R[];
}

/** Lecture d'une page : `count` lignes à partir de `from`, annulable. */
export type ReadPage<R> = (from: number, count: number, signal: AbortSignal) => Promise<PageOf<R>>;

interface Pages<R> {
  owner: string | null;
  total: number | null;
  /** Pages lues, par premier rang, avec la version qui les a lues. */
  read: ReadonlyMap<number, { version: string; rows: R[] }>;
  failed: Failure | null;
}

export interface PagedRows<R> {
  /** Lignes de la liste ; `null` tant que la première page n'est pas lue. */
  total: number | null;
  /** Ligne `i`, si sa page est lue. */
  row: (i: number) => R | undefined;
  /** Échec de la dernière lecture (les pages lues restent affichées). */
  error: Failure | null;
  retry: () => void;
}

/**
 * Premiers rangs des pages qui couvrent `first` à `last` (inclus) ; la première aussi tant que le
 * total n'est pas connu (chaque page le donne ensuite).
 */
export function pagesOf(first: number, last: number, total: number | null): number[] {
  const out = new Set<number>(total === null ? [0] : []);
  const end = total === null ? last : Math.min(last, total - 1);
  for (let from = Math.floor(Math.max(0, first) / PAGE) * PAGE; from <= end; from += PAGE) out.add(from);
  return [...out].sort((a, b) => a - b);
}

/**
 * Lignes d'une liste lue par pages. `owner` : propriétaire (session et liste ; `null` : rien à lire) ;
 * `version` : la changer relit les pages visibles ; `first`, `last` : rangs visibles.
 */
export function usePagedRows<R>(
  owner: string | null,
  version: string,
  read: ReadPage<R>,
  first: number,
  last: number,
): PagedRows<R> {
  const [state, setState] = useState<Pages<R>>({ owner, total: null, read: new Map(), failed: null });
  const [attempt, setAttempt] = useState(0);
  if (state.owner !== owner) setState({ owner, total: null, read: new Map(), failed: null });
  const pages: Pages<R> = state.owner === owner ? state : { owner, total: null, read: new Map(), failed: null };
  const reader = useRef(read);
  useEffect(() => {
    reader.current = read;
  });
  /** Lectures en cours, par clé `propriétaire|from|version`. */
  const inFlight = useRef(new Map<string, AbortController>());

  const wanted = pagesOf(first, last, pages.total);
  const wantedKey = wanted.join(",");
  /** Pages voulues au dernier rendu : jamais évincées (lues par l'éviction, hors du rendu). */
  const wantedNow = useRef<readonly number[]>(wanted);
  useEffect(() => {
    wantedNow.current = wantedKey === "" ? [] : wantedKey.split(",").map(Number);
  }, [wantedKey]);
  const failed = pages.failed !== null;
  const read_ = pages.read;

  useEffect(() => {
    const flying = inFlight.current;
    // Lectures devenues inutiles (page hors de vue, autre version, autre propriétaire) : abandonnées.
    const keep = new Set(owner === null ? [] : wantedKey.split(",").map((f) => `${owner}|${f}|${version}`));
    for (const [key, ctrl] of flying) {
      if (!keep.has(key)) {
        ctrl.abort();
        flying.delete(key);
      }
    }
    if (owner === null || failed) return;
    for (const f of wantedKey.split(",")) {
      const from = Number(f);
      const have = read_.get(from);
      if (have !== undefined && have.version === version) continue;
      const key = `${owner}|${from}|${version}`;
      if (flying.has(key)) continue;
      const ctrl = new AbortController();
      flying.set(key, ctrl);
      reader.current(from, PAGE, ctrl.signal).then(
        (page) => {
          if (flying.get(key) === ctrl) flying.delete(key);
          if (ctrl.signal.aborted) return;
          setState((s) => {
            if (s.owner !== owner) return s;
            const next = new Map(s.read);
            next.set(from, { version, rows: page.rows });
            // Pages gardées bornées : parmi celles qui ne sont pas voulues (visibles ou lues
            // pour la vue courante), les plus éloignées de la vue partent d'abord ; une page voulue
            // n'est jamais évincée (sinon deux pages s'évinceraient l'une l'autre sans fin).
            const keepers = new Set([...wantedNow.current, from]);
            const centre = wantedNow.current[0] ?? from;
            while (next.size > KEPT_PAGES) {
              let far: number | null = null;
              for (const k of next.keys()) {
                if (keepers.has(k)) continue;
                if (far === null || Math.abs(k - centre) > Math.abs(far - centre)) far = k;
              }
              if (far === null) break;
              next.delete(far);
            }
            return { ...s, total: page.total, read: next, failed: null };
          });
        },
        (e: unknown) => {
          if (flying.get(key) === ctrl) flying.delete(key);
          if (ctrl.signal.aborted || isAbort(e)) return;
          setState((s) => (s.owner === owner ? { ...s, failed: asFailure(e) } : s));
        },
      );
    }
  }, [owner, version, wantedKey, failed, read_, attempt]);

  // Démontage : plus aucune lecture en vol.
  useEffect(() => {
    const flying = inFlight.current;
    return () => {
      for (const ctrl of flying.values()) ctrl.abort();
      flying.clear();
    };
  }, []);

  return {
    total: pages.total,
    row: (i) => {
      const page = pages.read.get(Math.floor(i / PAGE) * PAGE);
      return page?.rows[i % PAGE];
    },
    error: pages.failed,
    retry: () => {
      setState((s) => (s.owner === owner ? { ...s, failed: null } : s));
      setAttempt((a) => a + 1);
    },
  };
}

/**
 * Version des données OTT de la session : structure, compteurs du rapport, fin de l'indexation et
 * tâches finies (jamais l'avancement de l'indexation, qui changerait à chaque paquet de lecture).
 */
export function useOttVersion(): string {
  const generation = useApp((s) => s.generation);
  const counts = useApp((s) =>
    s.reportCounts === null ? "" : `${s.reportCounts.errors}/${s.reportCounts.warnings}/${s.reportCounts.infos}`,
  );
  const indexed = useApp((s) => s.index?.complete === true);
  const finished = useApp((s) => Object.values(s.jobs).filter((j) => j.state === "done").length);
  return `${generation ?? ""}|${counts}|${indexed ? 1 : 0}|${finished}`;
}
