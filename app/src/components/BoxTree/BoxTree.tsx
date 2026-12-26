// Arbre des boîtes ISO BMFF (BoxTree.dc.html, UI.BOX.01, D8) : barre d'outils (recherche par type
// sur toute la portée avec compteur et suivant / précédent, filtre « seulement les boîtes avec un
// message », « Aller à » un offset ou un instant), fil d'Ariane, arbre à gauche (pastille de famille,
// 4CC, nom du registre, note, état en mots Q3 · A, cadenas, losange d'événement, LED agrégée, offset
// hexa, taille), détail de la boîte sélectionnée à droite (`BoxDetail`).
//
// Chargement à la demande : un niveau est lu par `boxes` (pages de `MAX_BOX_PAGE`, « suite » au-delà)
// à l'ouverture de son nœud, jamais avant ; les entrées d'une table ne sont jamais des nœuds (Q4). Un
// fMP4 local de plus de 1 000 fragments montre les groupes de `box_groups` (heures puis 10 min, ou par
// 1 000), lus par rang (`from` = `first_rank`) ; un groupe sans rang (boîte irrégulière) ramène à la
// liste à plat. Lignes de l'arbre virtualisées (`windowFor`).
//
// Clavier (F21, règle de focus unique) : ↑ ↓ Début Fin dans l'arbre, ← → replient et déplient
// (`useShortcuts` sur l'arbre) ; Ctrl+F, F3 / Maj+F3 et Ctrl+G seulement quand le focus est dans la
// vue (`useShortcuts` sur la vue, avant le Ctrl+G global de l'image) ; Page préc. / suiv. et Entrée
// sur une ligne de table (`useShortcuts` sur le détail).
import {
  SEARCH_PAGE,
  type BoxDetail as BoxDetailValue,
  type BoxGroupView,
  type BoxPage,
  type BoxScopeRef,
  type BoxSearchPage,
  type BoxView,
  type SessionId,
} from "@contract";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useReducer, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { useShortcuts } from "../../hooks/useShortcuts";
import { useViewport } from "../../hooks/useViewport";
import { formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { formatHex } from "../../format/pid";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Led, LED_LABEL_IDS } from "../Led/Led";
import { scrollTopFor, windowFor } from "../ReportTable/pages";
import { Tooltip } from "../Tooltip/Tooltip";
import { BoxDetail, GroupDetail, type EditTimes, type FrameLink, type TableApi } from "./BoxDetail";
import { LED_OF_SEVERITY, crumbOf, familyOf, intOf, isEventBox, isFaultWord, noteInt, parseGoto, pathKey, stateWord } from "./boxes";
import "./BoxTree.css";

/** Raccourcis de la vue Boîtes (maquette, F21) ; l'onglet garde `Alt+n` d'après son rang. */
export const BOX_SHORTCUTS = {
  search: "Ctrl+F",
  next: "F3",
  prev: "Shift+F3",
  goto: "Ctrl+G",
  fold: "ArrowLeft",
  unfold: "ArrowRight",
  pagePrev: "PageUp",
  pageNext: "PageDown",
  image: "Enter",
  /** Replier ou déplier la carte des octets (BoxesView, focus dans la vue). */
  map: "Alt+M",
} as const;

/** Hauteur d'une ligne de l'arbre (px), celle de la maquette. */
const ROW_H = 22;
/** Pages lues au plus pour atteindre une boîte (recherche, « Aller à ») : borne du parcours. */
const MAX_REVEAL_PAGES = 64;

/** Niveau lu : boîtes (à partir du rang `from` de la 1re lecture), suite non lue, état de la lecture. */
interface Level {
  boxes: BoxView[];
  truncated: boolean;
  status: "loading" | "ready" | "error";
  error: Failure | null;
}

type Row =
  | { type: "box"; key: string; box: BoxView; depth: number; parent: string | null; level: string }
  | { type: "group"; key: string; group: BoxGroupView; depth: number; parent: string | null; hour: boolean }
  | { type: "more"; key: string; depth: number; level: string; path: number[]; from: number }
  /** `hour` : groupe horaire dont les sous-groupes se lisent (« Réessayer » les relit). */
  | { type: "status"; key: string; depth: number; level: string; error: Failure | null; hour?: BoxGroupView };

/** Clé du niveau d'un groupe (`g:3`, sous-groupe `g:3.2`). */
const groupKey = (g: BoxGroupView, parent: BoxGroupView | null): string => (parent === null ? `g:${g.index}` : `g:${parent.index}.${g.index}`);

/** Niveau de la portée après le dernier groupe (`mfra`…). */
const AFTER = "after";

export interface BoxTreeProps {
  session: SessionId;
  scope: BoxScopeRef;
  /** Racine du fil d'Ariane (nom du fichier, du segment). */
  rootLabel: string;
  /** Premier niveau déjà lu (`SegmentDetail.boxes`). */
  initial?: BoxPage;
  /** Barre d'outils (onglet Boîtes) ; absente dans le détail d'un segment. */
  toolbar?: boolean;
  compact?: boolean;
  /** Groupes de `box_groups` (fMP4 local, portée du fichier). */
  grouped?: boolean;
  /** Fichier fragmenté : « Aller à » accepte un instant. */
  fragmented?: boolean;
  /** Vidéo (identifiant des requêtes d'image) d'une piste, par son track_ID ; liens des tables. */
  trackVideo?: (trackId: number) => number | null;
  /** 1re image (ordre de décodage) du segment de la portée, ou 0 pour un fragment ouvert seul :
   * liens des `trun` du 1er `moof`. */
  firstFrame?: number | null;
  /**
   * Boîte à montrer : par son offset dans la portée (rapport, cherchée par `box_goto`), ou par son
   * chemin (carte des octets).
   */
  target?: BoxTreeTarget | null;
  onTargetServed?: (served: BoxTreeTarget) => void;
  /** Boîte sélectionnée (ou aucune), à chaque changement : carte des octets. */
  onSelect?: (box: BoxView | null) => void;
  testId?: string;
}

/** Boîte à montrer dans l'arbre ; `nonce` distingue deux demandes de la même boîte. */
export type BoxTreeTarget = { offset: number; nonce: number } | { path: readonly number[]; nonce: number };

export function BoxTree({
  session,
  scope,
  rootLabel,
  initial,
  toolbar = true,
  compact = false,
  grouped = false,
  fragmented = false,
  trackVideo,
  firstFrame = null,
  target = null,
  onTargetServed,
  onSelect,
  testId = "box-tree",
}: BoxTreeProps): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const failureText = useFailureText();
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const baseId = useId();

  // Niveaux lus, gardés hors de l'état React (lus de façon synchrone par les parcours asynchrones) ;
  // `version` fait suivre l'affichage.
  const levels = useRef(new Map<string, Level>(initial === undefined ? [] : [["", { boxes: initial.boxes, truncated: initial.truncated, status: "ready", error: null }]]));
  const [version, bump] = useReducer((x: number) => x + 1, 0);
  const alive = useRef(new AbortController());
  useEffect(() => {
    const ctrl = new AbortController();
    alive.current = ctrl;
    return () => ctrl.abort();
  }, []);
  const setLevel = useCallback((key: string, lv: Level) => {
    levels.current.set(key, lv);
    bump();
  }, []);

  /** Lit la page du niveau `key` (filles de `path`) à partir du rang `from`, ajoutée à ce qui est lu. */
  const load = useCallback(
    async (key: string, path: number[], from: number): Promise<void> => {
      const cur = levels.current.get(key);
      setLevel(key, { boxes: cur?.boxes ?? [], truncated: cur?.truncated ?? false, status: "loading", error: null });
      try {
        const signal = alive.current.signal;
        const p = await client.query("boxes", { session, scope, path, ...(from > 0 ? { from } : {}) }, { signal });
        if (signal.aborted) return;
        const prev = levels.current.get(key)?.boxes ?? [];
        const last = prev.at(-1)?.path.at(-1) ?? -1;
        setLevel(key, { boxes: [...prev, ...p.boxes.filter((b) => (b.path.at(-1) ?? 0) > last)], truncated: p.truncated, status: "ready", error: null });
      } catch (e) {
        if (isAbort(e) || alive.current.signal.aborted) return;
        setLevel(key, { boxes: cur?.boxes ?? [], truncated: cur?.truncated ?? false, status: "error", error: asFailure(e) });
      }
    },
    [client, session, scope, setLevel],
  );

  /** Lit le niveau jusqu'à y trouver le rang `rank` (au plus `MAX_REVEAL_PAGES` pages). */
  const ensure = useCallback(
    async (key: string, path: number[], rank: number, from: number): Promise<boolean> => {
      for (let i = 0; i < MAX_REVEAL_PAGES; i++) {
        const lv = levels.current.get(key);
        if (lv?.boxes.some((b) => b.path.at(-1) === rank) === true) return true;
        if (lv !== undefined && lv.status === "ready" && !lv.truncated) return false;
        if (lv?.status === "error") return false;
        const last = lv?.boxes.at(-1)?.path.at(-1);
        await load(key, path, last === undefined ? from : last + 1);
      }
      return false;
    },
    [load],
  );

  // Groupes (Q4 · B) : `null` tant qu'ils ne sont pas lus ou sans groupement (liste à plat).
  const [groups, setGroups] = useState<BoxGroupView[] | null>(null);
  // Groupes tels que lus, et leur lecture : toute boîte à montrer (rapport, recherche, « Aller à »)
  // attend la réponse de `box_groups`, sans quoi elle parcourrait la liste à plat des fragments.
  const groupsRef = useRef<BoxGroupView[] | null>(null);
  const groupsReady = useRef<Promise<void>>(Promise.resolve());
  /** Sous-groupes lus d'un groupe horaire, `loading`, ou l'échec de leur lecture. */
  const subs = useRef(new Map<number, BoxGroupView[] | "loading" | { error: Failure }>());
  useEffect(() => {
    if (initial === undefined) void load("", [], 0);
    if (!grouped) return;
    const signal = alive.current.signal;
    groupsReady.current = client.query("box_groups", { session, scope }, { signal }).then(
      (g) => {
        // Un groupe sans rang (boîte irrégulière) : liste à plat (m-b de la Tâche 17b).
        if (g.groups.length === 0 || g.groups.some((x) => x.first_rank === null || x.end_rank === null)) return;
        groupsRef.current = g.groups;
        setGroups(g.groups);
        const end = g.groups.at(-1)?.end_rank ?? null;
        if (end !== null) void load(AFTER, [], end);
      },
      () => undefined,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps -- une fois par portée (la vue est remontée par sa clé)
  }, []);

  /** 1er rang d'un niveau de la portée : groupe (`g:3`) ou sous-groupe (`g:3.2`), suite des groupes. */
  const levelStart = (key: string): number => {
    if (key === AFTER) return groupsRef.current?.at(-1)?.end_rank ?? 0;
    const m = /^g:(\d+)(?:\.(\d+))?$/.exec(key);
    if (m === null) return 0;
    const g = groupsRef.current?.find((x) => x.index === Number(m[1]));
    if (m[2] === undefined) return g?.first_rank ?? 0;
    const list = subs.current.get(Number(m[1]));
    return (Array.isArray(list) ? list.find((x) => x.index === Number(m[2]))?.first_rank : null) ?? 0;
  };

  const loadSubs = useCallback(
    async (g: BoxGroupView): Promise<BoxGroupView[]> => {
      const have = subs.current.get(g.index);
      if (Array.isArray(have)) return have;
      subs.current.set(g.index, "loading");
      bump();
      try {
        const r = await client.query("box_groups", { session, scope, group: g.index }, { signal: alive.current.signal });
        subs.current.set(g.index, r.groups);
        bump();
        return r.groups;
      } catch (e) {
        if (isAbort(e)) subs.current.delete(g.index);
        else subs.current.set(g.index, { error: asFailure(e) });
        bump();
        return [];
      }
    },
    [client, session, scope],
  );

  // Ouverture, sélection, filtre.
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set());
  const [active, setActive] = useState<string | null>(null);
  const [only, setOnly] = useState(false);
  // Ligne à amener en vue au prochain rendu (sélection par la recherche, « Aller à », le rapport).
  const pendingScroll = useRef<string | null>(null);

  // Lignes visibles.
  const rows = useMemo(() => {
    void version;
    const out: Row[] = [];
    const pushLevel = (key: string, path: number[], depth: number, parent: string | null, bound: { min: number; max: number } | null): void => {
      const lv = levels.current.get(key);
      if (lv === undefined) {
        out.push({ type: "status", key: `${key}#status`, depth, level: key, error: null });
        return;
      }
      for (const b of lv.boxes) {
        const r = b.path.at(-1) ?? 0;
        if (bound !== null && (r < bound.min || r >= bound.max)) continue;
        if (only && b.led === null) continue;
        const k = pathKey(b.path);
        out.push({ type: "box", key: k, box: b, depth, parent, level: key });
        if (b.has_children && expanded.has(k)) pushLevel(k, b.path, depth + 1, k, null);
      }
      const last = lv.boxes.at(-1)?.path.at(-1);
      if (lv.status !== "ready") {
        out.push({ type: "status", key: `${key}#status`, depth, level: key, error: lv.error });
      } else if (lv.truncated && (bound === null || (last ?? -1) + 1 < bound.max) && !(bound !== null && last !== undefined && last + 1 < bound.min)) {
        out.push({ type: "more", key: `${key}#more`, depth, level: key, path, from: (last ?? -1) + 1 });
      }
    };
    const pushGroup = (g: BoxGroupView, parent: BoxGroupView | null, depth: number): void => {
      if (only && g.led === null) return;
      const key = groupKey(g, parent);
      const hour = parent === null && g.kind === "hour";
      out.push({ type: "group", key, group: g, depth, parent: parent === null ? null : groupKey(parent, null), hour });
      if (!expanded.has(key)) return;
      if (hour) {
        const list = subs.current.get(g.index);
        if (Array.isArray(list)) for (const sg of list) pushGroup(sg, g, depth + 1);
        else out.push({ type: "status", key: `${key}#status`, depth: depth + 1, level: key, error: typeof list === "object" ? list.error : null, hour: g });
        return;
      }
      pushLevel(key, [], depth + 1, key, { min: g.first_rank ?? 0, max: g.end_rank ?? 0 });
    };
    if (groups === null) {
      pushLevel("", [], 0, null, null);
    } else {
      const first = groups[0]?.first_rank ?? 0;
      if (first > 0) pushLevel("", [], 0, null, { min: 0, max: first });
      for (const g of groups) pushGroup(g, null, 0);
      if (levels.current.has(AFTER)) pushLevel(AFTER, [], 0, null, null);
    }
    return out;
  }, [version, expanded, only, groups]);

  const rowIndex = useMemo(() => new Map(rows.map((r, i) => [r.key, i])), [rows]);
  const activeIndex = active === null ? -1 : (rowIndex.get(active) ?? -1);
  const activeRow = activeIndex >= 0 ? rows[activeIndex] : undefined;
  const [activeBox, setActiveBox] = useState<BoxView | null>(null);
  const [activeGroup, setActiveGroup] = useState<BoxGroupView | null>(null);
  useEffect(() => onSelect?.(activeBox), [activeBox, onSelect]);

  /** Boîte au chemin `path`, si son niveau est lu. */
  const boxAt = useCallback((path: number[]): { box: BoxView; siblings: BoxView[] } | null => {
    const want = path.at(-1);
    const parents = path.length === 1 ? ["", AFTER, ...[...levels.current.keys()].filter((k) => k.startsWith("g:"))] : [pathKey(path.slice(0, -1))];
    for (const k of parents) {
      const lv = levels.current.get(k);
      const box = lv?.boxes.find((b) => b.path.at(-1) === want);
      if (lv !== undefined && box !== undefined) return { box, siblings: lv.boxes };
    }
    return null;
  }, []);

  const select = useCallback((row: Row | undefined, scroll = false) => {
    if (row === undefined || row.type === "more" || row.type === "status") return;
    setActive(row.key);
    if (row.type === "box") {
      setActiveBox(row.box);
      setActiveGroup(null);
    } else {
      setActiveGroup(row.group);
      setActiveBox(null);
    }
    if (scroll) pendingScroll.current = row.key;
  }, []);

  const expand = useCallback(
    (row: Row, open: boolean): void => {
      if (row.type !== "box" && row.type !== "group") return;
      if (row.type === "box" && !row.box.has_children) return;
      setExpanded((cur) => {
        if (cur.has(row.key) === open) return cur;
        const next = new Set(cur);
        if (open) next.add(row.key);
        else next.delete(row.key);
        return next;
      });
      if (!open) return;
      if (row.type === "box") {
        if (!levels.current.has(row.key)) void load(row.key, row.box.path, 0);
      } else if (row.hour) {
        void loadSubs(row.group);
      } else if (!levels.current.has(row.key)) {
        void load(row.key, [], row.group.first_rank ?? 0);
      }
    },
    [load, loadSubs],
  );
  const isOpen = (row: Row | undefined): boolean => row !== undefined && expanded.has(row.key);
  const expandable = (row: Row | undefined): boolean => row !== undefined && (row.type === "group" || (row.type === "box" && row.box.has_children));

  // Défilement de l'arbre (virtualisé).
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const attach = useCallback((el: HTMLDivElement | null) => {
    scrollerRef.current = el;
    setScroller(el);
  }, []);
  const viewport = useViewport(scroller);
  const [scrollTop, setScrollTop] = useState(0);
  const win = windowFor(rows.length, ROW_H, scrollTop, viewport);
  const showIndex = useCallback(
    (i: number) => {
      const el = scrollerRef.current;
      if (el === null || i < 0) return;
      const raw = scrollTopFor(i, rows.length, ROW_H, el.scrollTop, viewport);
      const st = raw > el.scrollTop ? Math.ceil(raw) : Math.floor(raw);
      if (el.scrollTop !== st) el.scrollTop = st;
      setScrollTop(st);
    },
    [rows.length, viewport],
  );
  useLayoutEffect(() => {
    const k = pendingScroll.current;
    const i = k === null ? undefined : rowIndex.get(k);
    if (i === undefined) return;
    pendingScroll.current = null;
    showIndex(i);
  });

  const move = (to: number): void => {
    const i = Math.max(0, Math.min(rows.length - 1, to));
    let j = i;
    // Lignes « suite » et d'état : sautées dans le sens du mouvement.
    const step = to >= activeIndex ? 1 : -1;
    while (j >= 0 && j < rows.length && (rows[j]?.type === "more" || rows[j]?.type === "status")) j += step;
    if (j < 0 || j >= rows.length) return;
    select(rows[j]);
    showIndex(j);
  };

  const treeRef = useRef<HTMLDivElement | null>(null);
  const onTreeKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (rows.length === 0) return;
    switch (e.key) {
      case "ArrowDown":
        move(activeIndex + 1);
        break;
      case "ArrowUp":
        move(activeIndex <= 0 ? 0 : activeIndex - 1);
        break;
      case "Home":
        move(0);
        break;
      case "End":
        move(rows.length - 1);
        break;
      case " ":
        if (activeRow !== undefined && expandable(activeRow)) expand(activeRow, !isOpen(activeRow));
        break;
      default:
        return;
    }
    e.preventDefault();
  };
  useShortcuts(
    [
      {
        keys: BOX_SHORTCUTS.fold,
        run: () => {
          if (activeRow === undefined) return;
          if (expandable(activeRow) && isOpen(activeRow)) expand(activeRow, false);
          else if ((activeRow.type === "box" || activeRow.type === "group") && activeRow.parent !== null) {
            const p = rowIndex.get(activeRow.parent);
            if (p !== undefined) {
              select(rows[p]);
              showIndex(p);
            }
          }
        },
      },
      {
        keys: BOX_SHORTCUTS.unfold,
        run: () => {
          if (activeRow === undefined || !expandable(activeRow)) return;
          if (!isOpen(activeRow)) expand(activeRow, true);
          else {
            const next = rows[activeIndex + 1];
            if (next !== undefined && next.depth > activeRow.depth) move(activeIndex + 1);
          }
        },
      },
    ],
    treeRef,
  );

  // Montrer une boîte : ses parents lus et ouverts (groupe compris), elle sélectionnée.
  const reveal = useCallback(
    async (path: number[], fragment: number | null, signal: AbortSignal, unfold = false): Promise<boolean> => {
      const top = path[0];
      if (top === undefined) return false;
      await groupsReady.current;
      if (signal.aborted) return false;
      const groups = groupsRef.current;
      const opened: string[] = [];
      let ok: boolean;
      if (groups !== null) {
        const inGroup = (g: BoxGroupView): boolean =>
          (g.first_rank !== null && g.end_rank !== null && top >= g.first_rank && top < g.end_rank) ||
          (fragment !== null && fragment >= g.first && fragment < g.first + g.count);
        const g = groups.find(inGroup);
        const lastEnd = groups.at(-1)?.end_rank ?? 0;
        if (g !== undefined) {
          opened.push(groupKey(g, null));
          let leaf = g;
          let leafKey = groupKey(g, null);
          if (g.kind === "hour") {
            const sg = (await loadSubs(g)).find(inGroup);
            if (sg === undefined) return false;
            leaf = sg;
            leafKey = groupKey(sg, g);
            opened.push(leafKey);
          }
          ok = await ensure(leafKey, [], top, leaf.first_rank ?? 0);
        } else if (top >= lastEnd) {
          ok = await ensure(AFTER, [], top, lastEnd);
        } else {
          ok = await ensure("", [], top, 0);
        }
      } else {
        ok = await ensure("", [], top, 0);
      }
      for (let k = 1; ok && k < path.length; k++) {
        const parent = path.slice(0, k);
        opened.push(pathKey(parent));
        ok = await ensure(pathKey(parent), parent, path[k] ?? 0, 0);
      }
      if (!ok || signal.aborted || alive.current.signal.aborted) return false;
      const found = boxAt(path);
      if (found === null) return false;
      const key = pathKey(path);
      // Boîte du rapport : sélectionnée et dépliée (HANDOFF).
      if (unfold && found.box.has_children) {
        opened.push(key);
        if (!levels.current.has(key)) void load(key, path, 0);
      }
      setExpanded((cur) => {
        const next = new Set(cur);
        for (const k of opened) next.add(k);
        return next;
      });
      setActive(key);
      setActiveBox(found.box);
      setActiveGroup(null);
      pendingScroll.current = key;
      return true;
    },
    [ensure, loadSubs, boxAt, load],
  );

  // Notice de la barre d'outils (« Aller à », recherche).
  const [notice, setNotice] = useState<string | null>(null);

  // Recherche par type (toute la portée, `box_search`).
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState<{ kind: string; only: boolean; total: number; capped: boolean; at: number; pages: Map<number, BoxSearchPage> } | null>(null);
  const [searching, setSearching] = useState(false);
  const goHit = useCallback(
    async (s: { kind: string; only: boolean; pages: Map<number, BoxSearchPage> }, i: number): Promise<void> => {
      const p = Math.floor(i / SEARCH_PAGE);
      let pageOf = s.pages.get(p);
      if (pageOf === undefined) {
        pageOf = await client.query("box_search", { session, scope, kind: s.kind, with_message: s.only, from: p * SEARCH_PAGE }, { signal: alive.current.signal });
        s.pages.set(p, pageOf);
      }
      const hit = pageOf.hits[i - p * SEARCH_PAGE];
      const place = pageOf.places[i - p * SEARCH_PAGE];
      if (hit !== undefined) await reveal(hit, place?.fragment ?? null, alive.current.signal);
    },
    [client, session, scope, reveal],
  );
  const runSearch = useCallback(
    async (dir: 1 | -1 | 0): Promise<void> => {
      const kind = query.trim();
      setNotice(null);
      if (kind === "") {
        setSearch(null);
        return;
      }
      try {
        if (search !== null && search.kind === kind && search.only === only && dir !== 0) {
          if (search.total === 0) return;
          const at = (search.at + dir + search.total) % search.total;
          setSearch({ ...search, at });
          await goHit(search, at);
          return;
        }
        setSearching(true);
        const first = await client.query("box_search", { session, scope, kind, with_message: only, from: 0 }, { signal: alive.current.signal });
        const s = { kind, only, total: first.total, capped: first.capped, at: first.total > 0 ? 0 : -1, pages: new Map([[0, first]]) };
        setSearch(s);
        setSearching(false);
        if (first.total > 0) await goHit(s, 0);
      } catch (e) {
        setSearching(false);
        if (!isAbort(e)) setNotice(failureText(asFailure(e)).message);
      }
    },
    [query, search, only, client, session, scope, goHit, failureText],
  );

  // « Aller à » : offset ou instant (`box_goto`).
  const [gotoText, setGotoText] = useState("");
  const runGoto = useCallback(
    async (text: string): Promise<void> => {
      setNotice(null);
      const at = parseGoto(text);
      if (at === null) {
        setNotice(t(fragmented ? "box-goto-invalid" : "box-goto-invalid-offset"));
        return;
      }
      if (at.type === "time" && !fragmented) {
        setNotice(t("box-goto-time-unfragmented"));
        return;
      }
      try {
        const loc = await client.query("box_goto", { session, scope, target: at }, { signal: alive.current.signal });
        if (loc === null || !(await reveal(loc.path, loc.fragment, alive.current.signal))) setNotice(t("box-goto-none"));
      } catch (e) {
        if (!isAbort(e)) setNotice(failureText(asFailure(e)).message);
      }
    },
    [client, session, scope, fragmented, reveal, t, failureText],
  );

  // Boîte demandée par le rapport (cherchée par son offset) ou par la carte (son chemin).
  // Servie une seule fois, une fois finie : une lecture interrompue (démontage) est reprise.
  const servedTarget = useRef<BoxTreeTarget | null>(null);
  useEffect(() => {
    const was = servedTarget.current;
    if (target === null || (was !== null && was.nonce === target.nonce && "path" in was === "path" in target)) return;
    const ctrl = new AbortController();
    const signal = ctrl.signal;
    const done = (): void => {
      servedTarget.current = target;
      onTargetServed?.(target);
    };
    const shown =
      "path" in target
        ? Promise.resolve().then(() => reveal([...target.path], null, signal))
        : client
            .query("box_goto", { session, scope, target: { type: "offset", offset: target.offset } }, { signal })
            .then((loc) => (loc === null ? false : reveal(loc.path, loc.fragment, signal, true)));
    shown
      .then(
        (ok) => {
          if (signal.aborted) return;
          if (!ok) setNotice(t("box-goto-none"));
          done();
        },
        (e: unknown) => {
          if (isAbort(e) || signal.aborted) return;
          setNotice(failureText(asFailure(e)).message);
          done();
        },
      );
    return () => ctrl.abort();
  }, [target, client, session, scope, reveal, onTargetServed, t, failureText]);

  // Raccourcis de la barre d'outils : seulement le focus dans la vue (F21).
  const viewRef = useRef<HTMLDivElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const gotoRef = useRef<HTMLInputElement | null>(null);
  useShortcuts(
    toolbar
      ? [
          { keys: BOX_SHORTCUTS.search, run: () => searchRef.current?.focus() },
          { keys: BOX_SHORTCUTS.next, run: () => void runSearch(1) },
          { keys: BOX_SHORTCUTS.prev, run: () => void runSearch(-1) },
          { keys: BOX_SHORTCUTS.goto, run: () => gotoRef.current?.focus() },
        ]
      : [],
    viewRef,
  );

  // Table du détail : Page préc. / suiv., Entrée (focus sur la table).
  const tableApi = useRef<TableApi | null>(null);
  const detailRef = useRef<HTMLElement | null>(null);
  const onTable = (e: KeyboardEvent | globalThis.KeyboardEvent): boolean => e.target instanceof Element && e.target.closest("[data-box-table]") !== null;
  useShortcuts(
    [
      { keys: BOX_SHORTCUTS.pagePrev, run: () => tableApi.current?.page(-1), enabled: onTable },
      { keys: BOX_SHORTCUTS.pageNext, run: () => tableApi.current?.page(1), enabled: onTable },
      { keys: BOX_SHORTCUTS.image, run: () => tableApi.current?.open(), enabled: onTable },
    ],
    detailRef,
  );

  // Échelles d'une liste d'édition (G4) : `mvhd` du film, `mdhd` et `stts` de sa piste, lus dans
  // l'arbre (niveaux lus au besoin, sans les ouvrir).
  const editTimes = useCallback(
    async (box: BoxView, signal: AbortSignal): Promise<EditTimes> => {
      const childOf = async (path: number[] | null, kind: string): Promise<BoxView | null> => {
        if (path === null || signal.aborted) return null;
        const key = pathKey(path);
        if (levels.current.get(key)?.status !== "ready") await load(key, path, 0);
        return levels.current.get(key)?.boxes.find((b) => b.kind === kind) ?? null;
      };
      const detailOf = (b: BoxView | null): Promise<BoxDetailValue | null> =>
        b === null || signal.aborted ? Promise.resolve(null) : client.query("box_detail", { session, scope, path: b.path, from: 0, count: 1 }, { signal }).catch(() => null);
      const field = (d: BoxDetailValue | null, name: string): number | null => intOf(d?.fields.find((f) => f.name === name)?.value);
      const trak = box.path.length >= 3 ? box.path.slice(0, -2) : null;
      const moov = trak !== null && trak.length >= 2 ? trak.slice(0, -1) : null;
      const movie = field(await detailOf(await childOf(moov, "mvhd")), "timescale");
      const mdia = await childOf(trak, "mdia");
      const media = field(await detailOf(await childOf(mdia?.path ?? null, "mdhd")), "timescale");
      const minf = await childOf(mdia?.path ?? null, "minf");
      const stbl = await childOf(minf?.path ?? null, "stbl");
      const stts = await detailOf(await childOf(stbl?.path ?? null, "stts"));
      const col = stts?.entries?.columns.indexOf("sample_delta") ?? -1;
      const delta = col < 0 ? null : intOf(stts?.entries?.rows[0]?.[col]);
      // Durée d'une image : piste vidéo seulement (un échantillon audio n'est pas une image).
      const hdlr = await detailOf(await childOf(mdia?.path ?? null, "hdlr"));
      const handler = hdlr?.fields.find((f) => f.name === "handler_type")?.value;
      return { movie, media, delta: handler?.type === "text" && handler.value === "vide" ? delta : null };
    },
    [client, session, scope, load],
  );

  // Lien d'une ligne de table vers son image (`stsz`, `stss` d'un MP4 ; `trun` du 1er fragment d'un segment).
  const linkOf = (box: BoxView): FrameLink | null => {
    if (trackVideo === undefined || !["stsz", "stz2", "stss", "trun"].includes(box.kind)) return null;
    let trackId: number | null = null;
    for (let k = box.path.length - 1; k >= 1 && trackId === null; k--) {
      const anc = boxAt(box.path.slice(0, k))?.box;
      if (anc !== undefined && (anc.kind === "trak" || anc.kind === "traf")) trackId = noteInt(anc.note, "box-note-track", "id");
    }
    const video = trackId === null ? null : trackVideo(trackId);
    if (video === null) return null;
    if (box.kind !== "trun") return scope.type === "file" ? { video, base: 0, by: box.kind === "stss" ? "value" : "index" } : null;
    // `trun` : dans un segment, ou dans un fragment ouvert seul (portée du fichier, 1re image 0).
    if (firstFrame === null) return null;
    const firstMoof = levels.current.get("")?.boxes.find((b) => b.kind === "moof");
    if (firstMoof === undefined || firstMoof.path[0] !== box.path[0]) return null;
    let base = firstFrame;
    const rank = box.path.at(-1) ?? 0;
    for (const s of boxAt(box.path)?.siblings ?? []) {
      if ((s.path.at(-1) ?? 0) >= rank) break;
      if (s.kind !== "trun") continue;
      const n = noteInt(s.note, "box-note-samples", "count");
      if (n === null) return null;
      base += n;
    }
    return { video, base, by: "index" };
  };

  // Fil d'Ariane de la boîte sélectionnée.
  const crumbs: { label: string; path: number[] | null }[] = [{ label: rootLabel, path: null }];
  if (activeBox !== null) {
    for (let k = 1; k <= activeBox.path.length; k++) {
      const p = activeBox.path.slice(0, k);
      const found = boxAt(p);
      crumbs.push({ label: found === null ? "?" : groups !== null && k === 1 ? found.box.kind : crumbOf(found.box, found.siblings), path: p });
    }
  } else if (activeGroup !== null) {
    crumbs.push({ label: groupLabel(activeGroup, t, l), path: null });
  }

  const digits = scope.type === "file" ? 8 : 6;
  const hitText =
    searching ? "…" : search === null ? "" : search.total === 0 ? "0" : `${formatInt(search.at + 1, l)} / ${formatInt(search.total, l)}${search.capped ? "+" : ""}`;

  const visible: JSX.Element[] = [];
  for (let i = win.first; i <= win.last; i++) {
    const r = rows[i];
    if (r === undefined) continue;
    visible.push(
      <TreeRow
        key={r.key}
        id={`${baseId}-r${i}`}
        row={r}
        top={win.top + (i - win.first) * ROW_H}
        selected={r.key === active}
        open={isOpen(r)}
        expandable={expandable(r)}
        compact={compact}
        digits={digits}
        upper={upper}
        onPick={() => {
          select(r);
          treeRef.current?.focus();
        }}
        onToggle={() => expand(r, !isOpen(r))}
        onMore={() => {
          if (r.type === "more") void load(r.level, r.path, r.from);
        }}
        onRetry={() => {
          if (r.type !== "status") return;
          if (r.hour !== undefined) {
            void loadSubs(r.hour);
            return;
          }
          const lv = levels.current.get(r.level);
          const last = lv?.boxes.at(-1)?.path.at(-1);
          const top = r.level.startsWith("g:") || r.level === AFTER || r.level === "";
          void load(r.level, top ? [] : r.level.split("/").map(Number), last === undefined ? levelStart(r.level) : last + 1);
        }}
        msg={msg}
        failureText={failureText}
      />,
    );
  }

  return (
    <div ref={viewRef} className={compact ? "bx compact" : "bx"} data-testid={testId}>
      {toolbar && (
        <div role="toolbar" aria-label={t("box-tools")} className="bx-tools">
          <Tooltip content={t("box-search-tip")} shortcut={BOX_SHORTCUTS.search}>
            <label className="bx-search">
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden="true">
                <circle cx="11" cy="11" r="7" />
                <path d="M20 20l-4-4" />
              </svg>
              <input
                ref={searchRef}
                type="search"
                className="mono"
                aria-label={t("box-search")}
                placeholder={t("box-search-ph")}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key !== "Enter") return;
                  e.preventDefault();
                  void runSearch(e.shiftKey ? -1 : 1);
                }}
              />
              <span className="bx-count mono" data-testid="box-search-count" aria-live="polite">
                {hitText}
              </span>
            </label>
          </Tooltip>
          <Tooltip content={t("box-search-prev-tip")} shortcut={BOX_SHORTCUTS.prev}>
            <button type="button" className="bx-icon" aria-label={t("box-search-prev")} onClick={() => void runSearch(-1)}>
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M18 15l-6-6-6 6" />
              </svg>
            </button>
          </Tooltip>
          <Tooltip content={t("box-search-next-tip")} shortcut={BOX_SHORTCUTS.next}>
            <button type="button" className="bx-icon" aria-label={t("box-search-next")} onClick={() => void runSearch(1)}>
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M6 9l6 6 6-6" />
              </svg>
            </button>
          </Tooltip>
          <Tooltip content={t("box-only-tip")}>
            <label className="bx-only">
              <input type="checkbox" checked={only} onChange={() => setOnly((o) => !o)} />
              {t("box-only")}
            </label>
          </Tooltip>
          <span className="bx-spacer" />
          {notice !== null && (
            <span className="bx-notice" role="status" data-testid="box-notice">
              {notice}
            </span>
          )}
          <Tooltip content={t(fragmented ? "box-goto-tip" : "box-goto-offset-tip")} shortcut={BOX_SHORTCUTS.goto}>
            <label className="bx-goto">
              <span>{t("box-goto")}</span>
              <input
                ref={gotoRef}
                type="text"
                className="mono"
                aria-label={t("box-goto")}
                placeholder={t(fragmented ? "box-goto-ph" : "box-goto-ph-offset")}
                value={gotoText}
                onChange={(e) => setGotoText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key !== "Enter") return;
                  e.preventDefault();
                  void runGoto(gotoText);
                }}
              />
            </label>
          </Tooltip>
        </div>
      )}
      {!toolbar && notice !== null && (
        <span className="bx-notice bx-notice--alone" role="status" data-testid="box-notice">
          {notice}
        </span>
      )}
      <nav aria-label={t("box-crumb")} className="bx-crumb mono">
        {crumbs.map((c, i) => (
          <span key={i} className="bx-crumb-item">
            {i > 0 && (
              <span aria-hidden="true" className="bx-crumb-sep">
                ›
              </span>
            )}
            <button
              type="button"
              className="bx-crumb-button"
              aria-current={i === crumbs.length - 1 ? "location" : undefined}
              onClick={() => {
                if (c.path === null) return;
                const k = pathKey(c.path);
                const idx = rowIndex.get(k);
                if (idx !== undefined) {
                  select(rows[idx]);
                  showIndex(idx);
                }
              }}
            >
              {c.label}
            </button>
          </span>
        ))}
      </nav>
      <div className="bx-split">
        <section aria-label={t("box-tree")} className="bx-tree">
          <div role="row" className="bx-tree-head">
            <span role="columnheader" className="bx-c-box">
              {t("box-col-box")}
            </span>
            <Tooltip content={t("box-col-offset-tip")}>
              <span role="columnheader" className="bx-c-off">
                {t("box-col-offset")}
              </span>
            </Tooltip>
            <Tooltip content={t("box-col-size-tip")}>
              <span role="columnheader" className="bx-c-size">
                {t("box-col-size")}
              </span>
            </Tooltip>
          </div>
          <div
            ref={(el) => {
              attach(el);
              treeRef.current = el;
            }}
            role="tree"
            aria-label={t("box-tree")}
            aria-activedescendant={activeIndex >= win.first && activeIndex <= win.last ? `${baseId}-r${activeIndex}` : undefined}
            tabIndex={0}
            className="bx-tree-scroller"
            data-testid="box-tree-scroller"
            onKeyDown={onTreeKey}
            onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          >
            <div className="bx-sizer" style={{ height: win.height }}>
              {visible}
            </div>
          </div>
          <Legend />
        </section>
        <section ref={detailRef} aria-label={t("box-detail")} className="bx-detail">
          {activeBox !== null ? (
            <BoxDetail
              key={pathKey(activeBox.path)}
              session={session}
              scope={scope}
              box={activeBox}
              link={linkOf(activeBox)}
              digits={digits}
              tableApi={tableApi}
              editTimes={editTimes}
            />
          ) : activeGroup !== null ? (
            <GroupDetail label={groupLabel(activeGroup, t, l)} group={activeGroup} />
          ) : (
            <p className="bx-none">{t("box-none")}</p>
          )}
        </section>
      </div>
    </div>
  );
}

/** Libellé d'un groupe : « 01:00 – 02:00 · fragments 1 801 – 3 600 », ou par nombre. */
export function groupLabel(g: BoxGroupView, t: (id: string, args?: Record<string, string | number>) => string, l: "fr" | "en"): string {
  const first = formatInt(g.first + 1, l);
  const last = formatInt(g.first + g.count, l);
  if (g.start_s === null || g.kind === "count") return t("box-group-count", { first, last });
  const span = g.kind === "hour" ? 3600 : 600;
  const hhmm = (s: number): string => {
    const m = Math.floor(s / 60);
    return `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
  };
  return t("box-group-time", { from: hhmm(g.start_s), to: hhmm(g.start_s + span), first, last });
}

/** Légende des états (Q3 · A). */
function Legend(): JSX.Element {
  const t = useT();
  return (
    <div role="note" aria-label={t("box-legend")} className="bx-legend">
      <span className="bx-legend-item">{t("box-legend-decoded")}</span>
      {(["recognized", "unknown", "truncated", "overflow", "invalid"] as const).map((w) => (
        <Tooltip key={w} content={t(`box-state-${w}-tip`)}>
          <span className="bx-legend-item">
            <span className={`box-state box-state--${w}`}>{t(`box-state-${w}`)}</span>
            {t(`box-state-${w}-head`)}
          </span>
        </Tooltip>
      ))}
    </div>
  );
}

function TreeRow({
  id,
  row,
  top,
  selected,
  open,
  expandable,
  compact,
  digits,
  upper,
  onPick,
  onToggle,
  onMore,
  onRetry,
  msg,
  failureText,
}: {
  id: string;
  row: Row;
  top: number;
  selected: boolean;
  open: boolean;
  expandable: boolean;
  compact: boolean;
  digits: number;
  upper: boolean;
  onPick: () => void;
  onToggle: () => void;
  onMore: () => void;
  onRetry: () => void;
  msg: ReturnType<typeof useMsg>;
  failureText: ReturnType<typeof useFailureText>;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const indent = { paddingLeft: row.depth * 14 };
  if (row.type === "more" || row.type === "status") {
    return (
      <div id={id} role="treeitem" aria-level={row.depth + 1} aria-selected={false} className="bx-row bx-row--aux" style={{ top }}>
        <span className="bx-c-box" style={indent}>
          {row.type === "more" ? (
            <button type="button" className="bx-more" data-testid="box-more" onClick={onMore}>
              {t("box-more")}
            </button>
          ) : row.error === null ? (
            <span className="bx-loading">{t("box-loading")}</span>
          ) : (
            <span className="bx-error">
              {failureText(row.error).message}{" "}
              <button type="button" className="bx-more" onClick={onRetry}>
                {t("box-retry")}
              </button>
            </span>
          )}
        </span>
      </div>
    );
  }
  const caret = (
    <span
      role="presentation"
      className="bx-caret"
      data-testid="box-caret"
      style={{ visibility: expandable ? "visible" : "hidden", transform: open ? "rotate(90deg)" : undefined }}
      onClick={(e) => {
        e.stopPropagation();
        onToggle();
      }}
    >
      <svg width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M9 6l6 6-6 6" />
      </svg>
    </span>
  );
  if (row.type === "group") {
    const g = row.group;
    const label = groupLabel(g, t, l);
    return (
      <div
        id={id}
        role="treeitem"
        aria-level={row.depth + 1}
        aria-selected={selected}
        aria-expanded={open}
        className={selected ? "bx-row bx-row--sel" : "bx-row"}
        style={{ top }}
        data-testid="box-group"
        title={t("box-group-tip")}
        onClick={onPick}
        onDoubleClick={onToggle}
      >
        <span className="bx-c-box" style={indent}>
          {caret}
          <span className="bx-fam bx-fam--frag" aria-hidden="true" />
          <span className="bx-group-label">{label}</span>
          {g.led !== null && <Led state={LED_OF_SEVERITY[g.led]} size={11} label={t(LED_LABEL_IDS[LED_OF_SEVERITY[g.led]])} />}
        </span>
        <span className="bx-c-off mono" />
        <span className="bx-c-size mono" />
      </div>
    );
  }
  const b = row.box;
  const word = stateWord(b.state, b.known);
  const family = familyOf(b.kind);
  const note = b.note === null ? "" : msg(b.note);
  const tip = [`${b.kind}${b.name === null ? "" : ` · ${b.name}`} @ ${formatInt(b.offset, l)} · ${t("box-size-bytes", { size: formatInt(b.size, l) })}`, word === null ? null : t(`box-state-${word}-tip`)]
    .filter((x) => x !== null)
    .join(" · ");
  return (
    <div
      id={id}
      role="treeitem"
      aria-level={row.depth + 1}
      aria-selected={selected}
      aria-expanded={expandable ? open : undefined}
      className={selected ? "bx-row bx-row--sel" : "bx-row"}
      style={{ top }}
      data-testid="box-row"
      data-kind={b.kind}
      data-path={pathKey(b.path)}
      title={tip}
      onClick={onPick}
      onDoubleClick={onToggle}
    >
      <span className="bx-c-box" style={indent}>
        {caret}
        <span className={`bx-fam bx-fam--${word === "unknown" ? "unknown" : family}`} aria-hidden="true" />
        <span className={word === "unknown" ? "bx-kind bx-kind--unknown" : "bx-kind"} translate="no">
          {b.kind}
        </span>
        {!compact && b.name !== null && (
          <span className="bx-name" translate="no">
            {b.name}
          </span>
        )}
        {note !== "" && <span className="bx-note">{note}</span>}
        {word !== null && (
          <span className={`box-state box-state--${word}`} data-testid="box-state" data-fault={isFaultWord(word) || undefined}>
            {t(`box-state-${word}`)}
          </span>
        )}
        {b.encrypted && (
          <svg role="img" aria-label={t("box-lock")} width="10" height="11" viewBox="0 0 10 11" className="bx-lock">
            <rect x="1" y="4.5" width="8" height="6" rx="1" fill="none" stroke="currentColor" strokeWidth="1.2" />
            <path d="M3 4.5V3a2 2 0 014 0v1.5" fill="none" stroke="currentColor" strokeWidth="1.2" />
          </svg>
        )}
        {isEventBox(b.kind) && (
          <svg role="img" aria-label={t("box-event")} width="9" height="9" viewBox="0 0 12 12" className="bx-evt">
            <path d="M6 0.8L11.2 6 6 11.2 0.8 6z" fill="currentColor" />
          </svg>
        )}
        {b.led !== null && <Led state={LED_OF_SEVERITY[b.led]} size={11} label={t(LED_LABEL_IDS[LED_OF_SEVERITY[b.led]])} />}
      </span>
      <span className="bx-c-off mono" data-testid="box-offset">
        {formatHex(b.offset, digits, upper)}
      </span>
      <span className="bx-c-size mono" data-testid="box-size">
        {formatInt(b.size, l)}
      </span>
    </div>
  );
}
