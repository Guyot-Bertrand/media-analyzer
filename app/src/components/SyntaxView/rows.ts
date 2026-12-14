// Lignes des deux arbres de la vue Syntaxe : unités (jeux en vigueur à gauche, unités de l'access
// unit à droite) et nœuds aplatis du moteur (`UnitTreeView.nodes`, parent avant enfants, sous-arbre
// contigu `children = [first, end)`). Aucune donnée calculée sur le flux : seulement le parcours
// des nœuds rendus, le dépliage et la recherche par nom.
import type { ActiveParamView, SyntaxFrame, SyntaxNodeView, UnitTreeView } from "@contract";

export type PaneId = "params" | "au";

/** Unité affichée : un arbre et la place de ses octets. */
export interface UnitEntry {
  key: string;
  pane: PaneId;
  tree: UnitTreeView;
  /** Image dont l'AU porte les octets de l'unité (`syntax_bytes`). */
  decodeIdx: number;
  /** 1er octet de l'unité dans cette AU ; `null` : inconnu. */
  auOffset: number | null;
  /** Jeu en vigueur (arbre de gauche) et rang de l'arbre dans le jeu. */
  set: ActiveParamView | null;
  treeIdx: number;
  /** Type de l'unité (arbre de droite). */
  unitType: number | null;
}

/** Ligne : en-tête d'unité (`node` nul) ou nœud de l'arbre. */
export interface SyntaxRow {
  key: string;
  unit: UnitEntry;
  node: number | null;
  depth: number;
  hasChildren: boolean;
  expanded: boolean;
  parent: string | null;
}

/** Unités des deux arbres d'une image. */
export function unitsOf(frame: SyntaxFrame): { params: UnitEntry[]; au: UnitEntry[] } {
  const params: UnitEntry[] = [];
  frame.active.forEach((set, s) => {
    set.trees.forEach((u, j) => {
      params.push({
        key: `p${s}.${j}`,
        pane: "params",
        tree: u.tree,
        decodeIdx: set.decode_idx,
        auOffset: u.offset,
        set,
        treeIdx: j,
        unitType: null,
      });
    });
  });
  const au = frame.units.map(
    (u, i): UnitEntry => ({
      key: `a${i}`,
      pane: "au",
      tree: u.tree,
      decodeIdx: frame.decode_idx,
      auOffset: u.offset,
      set: null,
      treeIdx: 0,
      unitType: u.unit_type,
    }),
  );
  return { params, au };
}

export const rowKey = (unit: UnitEntry, node: number | null): string => (node === null ? unit.key : `${unit.key}:${node}`);

/** Rang qui suit le sous-arbre du nœud `k`. */
export function nextSibling(nodes: readonly SyntaxNodeView[], k: number): number {
  const end = nodes[k]?.children[1] ?? k + 1;
  return Math.max(k + 1, end);
}

/** Le nœud `k` a des enfants. */
export function hasChildren(nodes: readonly SyntaxNodeView[], k: number): boolean {
  const c = nodes[k]?.children;
  return c !== undefined && c[1] > c[0];
}

const parentsCache = new WeakMap<UnitTreeView, Int32Array>();

/** Parent de chaque nœud (−1 : nœud de premier niveau), d'après les sous-arbres contigus. */
export function parentsOf(tree: UnitTreeView): Int32Array {
  const cached = parentsCache.get(tree);
  if (cached !== undefined) return cached;
  const nodes = tree.nodes;
  const out = new Int32Array(nodes.length).fill(-1);
  const stack: number[] = [];
  for (let k = 0; k < nodes.length; k++) {
    while (stack.length > 0 && k >= (nodes[stack[stack.length - 1] ?? 0]?.children[1] ?? 0)) stack.pop();
    out[k] = stack.length > 0 ? (stack[stack.length - 1] ?? -1) : -1;
    if (hasChildren(nodes, k)) stack.push(k);
  }
  parentsCache.set(tree, out);
  return out;
}

/** Clés des lignes qui contiennent le nœud `k` (en-tête d'unité compris), du haut vers le bas. */
export function ancestorKeys(unit: UnitEntry, k: number): string[] {
  const parents = parentsOf(unit.tree);
  const out: string[] = [];
  for (let p = parents[k] ?? -1; p >= 0; p = parents[p] ?? -1) out.push(rowKey(unit, p));
  out.push(unit.key);
  return out.reverse();
}

/** Lignes visibles : chaque unité, puis ses nœuds dépliés. */
export function flatten(units: readonly UnitEntry[], isOpen: (key: string) => boolean): SyntaxRow[] {
  const rows: SyntaxRow[] = [];
  for (const unit of units) {
    const nodes = unit.tree.nodes;
    const open = isOpen(unit.key);
    rows.push({ key: unit.key, unit, node: null, depth: 0, hasChildren: nodes.length > 0, expanded: open, parent: null });
    if (!open) continue;
    const walk = (from: number, end: number, depth: number, parent: string): void => {
      for (let k = from; k < end; k = nextSibling(nodes, k)) {
        const key = rowKey(unit, k);
        const children = hasChildren(nodes, k);
        const expanded = children && isOpen(key);
        rows.push({ key, unit, node: k, depth, hasChildren: children, expanded, parent });
        const c = nodes[k]?.children;
        if (expanded && c !== undefined) walk(c[0], c[1], depth + 1, key);
      }
    };
    walk(0, nodes.length, 1, unit.key);
  }
  return rows;
}

/** Nœud trouvé : unité et rang. */
export interface NodeRef {
  unit: UnitEntry;
  node: number;
}

/** Nœuds dont le nom contient `query` (casse ignorée), dans l'ordre des lignes. */
export function searchNodes(units: readonly UnitEntry[], query: string): NodeRef[] {
  const q = query.trim().toLowerCase();
  if (q === "") return [];
  const out: NodeRef[] = [];
  for (const unit of units) {
    unit.tree.nodes.forEach((n, k) => {
      if (n.name.toLowerCase().includes(q)) out.push({ unit, node: k });
    });
  }
  return out;
}

/** Nœuds en faute (règle violée), dans l'ordre des lignes. */
export function faultNodes(units: readonly UnitEntry[]): NodeRef[] {
  const out: NodeRef[] = [];
  for (const unit of units) {
    unit.tree.nodes.forEach((n, k) => {
      if (n.fault !== null) out.push({ unit, node: k });
    });
  }
  return out;
}

/** État du dépliage : tout replié ou tout déplié, sauf les lignes basculées. */
export interface Expansion {
  all: boolean;
  flipped: ReadonlySet<string>;
}

export const isOpenIn = (e: Expansion) => (key: string): boolean => e.all !== e.flipped.has(key);

/** Dépliage avec les lignes `keys` ouvertes. */
export function opened(e: Expansion, keys: readonly string[]): Expansion {
  const flipped = new Set(e.flipped);
  for (const k of keys) {
    if (e.all) flipped.delete(k);
    else flipped.add(k);
  }
  return { all: e.all, flipped };
}

/** Dépliage avec la ligne `key` ouverte ou fermée. */
export function toggled(e: Expansion, key: string, open: boolean): Expansion {
  const flipped = new Set(e.flipped);
  if (open === e.all) flipped.delete(key);
  else flipped.add(key);
  return { all: e.all, flipped };
}
