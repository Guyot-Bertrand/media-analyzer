// Sélection dans le rapport d'un message demandé ailleurs (`reportReveal`, voir `reveal.ts`) : son
// rang est cherché dans la liste affichée (regroupée : dans son groupe, alors déplié ; sinon dans le
// rapport entier), puis la ligne est rendue active et visible. Message absent sous les filtres de
// l'écran : les filtres sont levés et la recherche reprend ; absent sans filtre (groupes coupés,
// analyse remplacée) : la demande est abandonnée. Une demande dépassée par une autre navigation
// (`holds`) n'a aucun effet. Une recherche commencée n'est pas abandonnée pour une simple relecture
// des compteurs (fréquentes pendant une analyse) ; elle l'est pour une autre demande, une autre
// liste ou une autre session.
import type { ReportGroup, SessionId } from "@contract";
import { useEffect, useLayoutEffect, useRef } from "react";
import { useApp, useAppStore, useClient } from "../../store/context";
import type { ReportReveal } from "../../store/app";
import { expandable, groupKey } from "./pages";
import { rankOf } from "./reveal";
import type { Segment } from "./useReportRows";

export interface RevealTarget {
  session: SessionId | null;
  /** Compteurs (et groupes, si regroupé) lus pour la liste courante. */
  ready: boolean;
  grouped: boolean;
  groups: readonly ReportGroup[];
  groupSegs: readonly Segment[];
  /** Rapport entier sous le filtre de l'écran. */
  all: Segment;
  expandedKeys: ReadonlySet<string>;
  /** Un filtre de l'écran est posé. */
  filtered: boolean;
  clearFilters: () => void;
  /** Déplie le groupe de clé `key`. */
  expand: (key: string) => void;
  /** Rend active et visible la ligne `index` de la liste (une fois la liste à jour). */
  select: (index: number) => void;
  /** Lecture en échec pendant la recherche : la demande est abandonnée, l'échec dit. */
  fail: (e: unknown) => void;
}

/** Rang de l'en-tête du groupe `gi` avec les groupes dépliés `keys`. */
function headIndex(groups: readonly ReportGroup[], gi: number, keys: ReadonlySet<string>): number {
  let i = 0;
  for (let k = 0; k < gi; k++) {
    const g = groups[k];
    if (g !== undefined) i += 1 + (expandable(g) && keys.has(groupKey(g)) ? g.stored : 0);
  }
  return i;
}

export function useReveal(o: RevealTarget): void {
  const client = useClient();
  const store = useAppStore();
  const reveal = useApp((s) => s.reportReveal);
  const latest = useRef(o);
  // À jour dès la validation du rendu (relu par la recherche, jamais pendant le rendu).
  useLayoutEffect(() => {
    latest.current = o;
  });
  const inflight = useRef<{ reveal: ReportReveal; list: string; ctrl: AbortController } | null>(null);
  useEffect(() => () => inflight.current?.ctrl.abort(), []);

  const list = `${o.session ?? ""}|${o.grouped ? 1 : 0}|${o.all.key}`;
  const { session, ready } = o;
  useEffect(() => {
    const clear = (): void => {
      if (store.getState().reportReveal === reveal) store.setState({ reportReveal: null });
    };
    const cur = inflight.current;
    if (cur !== null && cur.reveal === reveal && cur.list === list) return;
    cur?.ctrl.abort();
    inflight.current = null;
    if (reveal === null || session === null) return;
    if (reveal.session !== session || !reveal.holds()) {
      clear();
      return;
    }
    if (!ready) return;
    const ctrl = new AbortController();
    inflight.current = { reveal, list, ctrl };
    const t = latest.current;
    const search = async (): Promise<{ index: number; expand: string | null } | null> => {
      if (!t.grouped) {
        const rank = await rankOf(client, session, t.all.filter, t.all.count, reveal.seq, ctrl.signal);
        return rank === null ? null : { index: rank, expand: null };
      }
      const gi = t.groups.findIndex((g) => g.id === reveal.id && g.pid === reveal.pid);
      const g = t.groups[gi];
      const seg = t.groupSegs[gi];
      if (g === undefined || seg === undefined) return null;
      if (!expandable(g)) return g.first_seq === reveal.seq ? { index: headIndex(t.groups, gi, t.expandedKeys), expand: null } : null;
      const rank = await rankOf(client, session, seg.filter, seg.count, reveal.seq, ctrl.signal);
      if (rank === null) return null;
      const key = groupKey(g);
      const keys = new Set(t.expandedKeys).add(key);
      return { index: headIndex(t.groups, gi, keys) + 1 + rank, expand: key };
    };
    const done = (): boolean => {
      if (inflight.current?.ctrl !== ctrl) return false;
      inflight.current = null;
      return true;
    };
    search().then(
      (found) => {
        if (ctrl.signal.aborted || !done()) return;
        const now = latest.current;
        if (!reveal.holds()) {
          clear();
        } else if (found === null) {
          // Filtres levés : la recherche reprend sur la nouvelle liste (la demande reste posée).
          if (now.filtered) now.clearFilters();
          else clear();
        } else {
          if (found.expand !== null) now.expand(found.expand);
          now.select(found.index);
          clear();
        }
      },
      (e: unknown) => {
        if (ctrl.signal.aborted || !done()) return;
        clear();
        if (reveal.holds()) latest.current.fail(e);
      },
    );
  }, [client, store, reveal, list, session, ready]);
}
