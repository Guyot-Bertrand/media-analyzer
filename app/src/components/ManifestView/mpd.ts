// Modèle de la vue Manifeste d'un MPD (UI.DASH.MANIFEST.01) : lignes affichées (texte reçu, coupé à
// la largeur de la vue ; éléments repliés ; segments calculés sous la ligne que le moteur désigne),
// renvoi du rapport sur un élément, texte d'une sélection. Le texte n'est jamais modifié.
import type { ComputedSegmentLine, ManifestLine } from "@contract";

/** Segments calculés lus jusqu'ici pour la Representation choisie. */
export interface Computed {
  /** Ligne du MPD sous laquelle les montrer. */
  anchor: number;
  total: number;
  capped: boolean;
  rows: readonly ComputedSegmentLine[];
  /** Premier rang pas encore demandé. */
  next: number;
}

/** Ligne affichée : morceau d'une ligne du MPD, en-tête des segments calculés, segment, suite. */
export type MpdRow =
  | {
      type: "text";
      /** Rang dans `lines` ; numéro de ligne moins un. */
      at: number;
      from: number;
      to: number;
      /** Dernier morceau de sa ligne. */
      last: boolean;
      /** Dernière ligne que son repli cache (numéro) ; `null` : rien à replier. */
      hides: number | null;
      open: boolean;
    }
  | { type: "block" }
  | { type: "segment"; segment: ComputedSegmentLine }
  | { type: "more"; left: number };

/** Largeur d'une tabulation, en caractères (`tab-size` de la feuille de style). */
const TAB = 2;

const isLow = (c: number): boolean => c >= 0xdc00 && c <= 0xdfff;

/**
 * Coupes d'une ligne en morceaux d'au plus `cols` caractères, jamais au milieu d'une paire de
 * substitution : débuts des morceaux, puis la longueur de la ligne.
 */
export function wrapOf(text: string, cols: number): number[] {
  if (text.length * TAB <= cols) return [0, text.length];
  let tabs = 0;
  while (text.charCodeAt(tabs) === 9) tabs++;
  const width = Math.max(1, cols - Math.min(tabs * (TAB - 1), Math.floor(cols / 2)));
  const cuts = [0];
  for (let at = width; at < text.length; at += width) cuts.push(isLow(text.charCodeAt(at)) ? at - 1 : at);
  cuts.push(text.length);
  return cuts;
}

/**
 * La ligne ne tient que la fin d'une balise (`</a>`, ou `x="1"/>` d'une balise sur plusieurs lignes) :
 * aucun autre élément, texte ni commentaire.
 */
function onlyCloses(text: string): boolean {
  const t = text.trim();
  return t.lastIndexOf("<") <= 0 && (t.startsWith("</") || !t.startsWith("<")) && t.indexOf(">") === t.length - 1;
}

/**
 * Dernière ligne cachée par le repli de la ligne `at` : la fin de son bloc, moins cette ligne si elle
 * tient autre chose ; `null` : rien à replier.
 */
export function hiddenTo(lines: readonly ManifestLine[], at: number): number | null {
  const end = lines[at]?.fold_end;
  if (end == null) return null;
  const to = onlyCloses(lines[end - 1]?.text ?? "") ? end : end - 1;
  return to > at + 1 ? to : null;
}

/**
 * Lignes affichées, dans l'ordre. `folded` : numéros des lignes repliées ; `computed` : segments
 * calculés à montrer (`null` : aucun), déroulés si `blockOpen`.
 */
export function mpdRows(
  lines: readonly ManifestLine[],
  folded: ReadonlySet<number>,
  cols: number,
  computed: Computed | null,
  blockOpen: boolean,
): MpdRow[] {
  const out: MpdRow[] = [];
  for (let at = 0; at < lines.length; at++) {
    const text = lines[at]?.text ?? "";
    const hides = hiddenTo(lines, at);
    const open = hides === null || !folded.has(at + 1);
    const cuts = wrapOf(text, cols);
    for (let k = 0; k + 1 < cuts.length; k++) {
      out.push({ type: "text", at, from: cuts[k] ?? 0, to: cuts[k + 1] ?? text.length, last: k + 2 === cuts.length, hides, open });
    }
    if (!open) {
      at = hides - 1;
      continue;
    }
    if (computed === null || computed.anchor !== at + 1) continue;
    out.push({ type: "block" });
    if (!blockOpen) continue;
    for (const segment of computed.rows) out.push({ type: "segment", segment });
    if (computed.next < computed.total) out.push({ type: "more", left: computed.total - computed.next });
  }
  return out;
}

/** Même ligne affichée, après un repli, une nouvelle page ou un changement de largeur. */
export function sameRow(a: MpdRow, b: MpdRow): boolean {
  if (a.type === "text") return b.type === "text" && a.at === b.at && a.from >= b.from && (a.from < b.to || b.last);
  if (a.type === "segment") return b.type === "segment" && a.segment.rank === b.segment.rank;
  return a.type === b.type;
}

/** Rang, dans `rows`, de la ligne `row` d'avant ; -1 si elle n'y est plus. */
export function placeOf(rows: readonly MpdRow[], row: MpdRow): number {
  return rows.findIndex((r) => sameRow(row, r));
}

/** Dernière ligne de texte de `rows` qui n'est pas après `text` ; -1 : aucune. */
function lastTextTo(rows: readonly MpdRow[], text: { at: number; from: number }): number {
  return rows.findLastIndex((r) => r.type === "text" && (r.at < text.at || (r.at === text.at && r.from <= text.from)));
}

/** Rang de la ligne de texte qui précède celle du rang `i`, ou elle-même ; -1 : aucune. */
function textAbove(rows: readonly MpdRow[], i: number): number {
  let at = i;
  while (at >= 0 && rows[at]?.type !== "text") at--;
  return at;
}

/**
 * Place dans la vue : une ligne, la ligne de texte qui la précède, et la part cachée au-dessus (de 0 à
 * 1). « Afficher la suite » : la ligne sous celle qui le précède (`below`), la page lue en tenant la place.
 */
export interface MpdPlace {
  row: MpdRow;
  below: boolean;
  near: { at: number; from: number };
  part: number;
}

/** Place dont la première ligne est celle du rang `i`. */
export function placeAt(rows: readonly MpdRow[], i: number, part: number): MpdPlace | null {
  const below = rows[i]?.type === "more";
  const row = rows[below ? i - 1 : i];
  const text = rows[textAbove(rows, i)];
  return row === undefined || text?.type !== "text" ? null : { row, below, near: { at: text.at, from: text.from }, part };
}

/** Rang de la ligne de `place`, à défaut de la ligne de texte qui la précédait ; -1 : aucune. */
export function rowAtPlace(rows: readonly MpdRow[], place: MpdPlace | null): number {
  if (place === null) return -1;
  const same = placeOf(rows, place.row);
  return same >= 0 ? Math.min(rows.length - 1, place.below ? same + 1 : same) : lastTextTo(rows, place.near);
}

/**
 * Ligne qui tient lieu de repère quand `was` devient `rows` : celle du rang `i`, ou, partie (repli,
 * segments retirés), la ligne de texte qui la précède. « Afficher la suite » : la ligne qui en tient
 * la place, sous celle qui la précédait (la page lue s'il y en a une). Rangs d'avant et d'après ; `null` : aucune.
 */
export function anchorOf(was: readonly MpdRow[], rows: readonly MpdRow[], i: number): { from: number; to: number } | null {
  const row = was[i];
  if (row === undefined) return null;
  const above = row.type === "more" ? was[i - 1] : row;
  const same = above === undefined ? -1 : placeOf(rows, above);
  if (same >= 0) return { from: i, to: Math.min(rows.length - 1, above === row ? same : same + 1) };
  const from = textAbove(was, i);
  const text = was[from];
  if (text?.type !== "text") return null;
  const to = lastTextTo(rows, text);
  return to < 0 ? null : { from, to };
}

/** `folded` sans les blocs qui cachent la ligne `line`, ni celui qu'elle ouvre. */
export function unfolded(lines: readonly ManifestLine[], folded: ReadonlySet<number>, line: number): ReadonlySet<number> {
  return new Set([...folded].filter((f) => f > line || (hiddenTo(lines, f - 1) ?? 0) < line));
}

/**
 * Place, dans sa ligne, de l'élément que désigne `path` (position d'un message). Le chemin peut finir
 * par un attribut, ou par un élément que le moteur ne situe pas (`S[3]`) : son parent le plus proche.
 * 0 si la ligne n'a qu'un élément.
 */
export function columnOf(line: ManifestLine | undefined, path: string | null): number {
  if (line?.elements == null || path === null) return 0;
  const places = new Map(line.elements.map((e) => [e.path, e.column]));
  for (let p = path; ; ) {
    const column = places.get(p);
    if (column !== undefined) return column;
    const cut = Math.max(p.lastIndexOf("/"), p.lastIndexOf("@"));
    if (cut <= 0) return 0;
    p = p.slice(0, cut);
  }
}

/** Texte reçu, de (`a`, `from`) à (`b`, `to`) : lignes repliées comprises, rien d'ajouté. */
export function textBetween(lines: readonly ManifestLine[], a: number, from: number, b: number, to: number): string {
  if (a === b) return (lines[a]?.text ?? "").slice(from, to);
  const inside = lines.slice(a + 1, b).map((l) => l.text);
  return [(lines[a]?.text ?? "").slice(from), ...inside, (lines[b]?.text ?? "").slice(0, to)].join("\n");
}
