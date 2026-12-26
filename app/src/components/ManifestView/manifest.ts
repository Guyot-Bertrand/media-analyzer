// Modèle de la vue Manifeste (UI.MANIFEST.01, HLS.RECON.07) : playlists du manifeste (maître,
// variantes, rendus), lignes affichées (texte d'origine numéroté, blocs de lignes reconstituées
// repliables et masquables) et coloration des balises HLS. Le texte n'est jamais modifié, ni à
// l'affichage ni à la copie (identifiants des URI compris : l'outil sert au diagnostic).
import type { ManifestLine, ManifestRef, StructureNode } from "@contract";
import { isDash } from "../StructureTree/dash";
import { bandwidthLabel } from "../StructureTree/tree";

/** Clé d'une playlist (comme les paramètres `playlist` du moteur). */
export function playlistKey(r: ManifestRef): string {
  switch (r.type) {
    case "master":
      return "master";
    case "variant":
      return `variant:${r.variant}`;
    case "rendition":
      return `rendition:${r.rendition}`;
  }
}

/** Playlist proposée par la vue : sa référence, son nœud de l'arbre (`null` : maître). */
export interface PlaylistChoice {
  ref: ManifestRef;
  node: StructureNode | null;
}

/**
 * Playlists du manifeste, dans l'ordre de l'arbre : maître, variantes, rendus. Les sous-titres codés
 * (`CLOSED-CAPTIONS`, sans playlist en HLS) n'en ont pas.
 */
export function playlistsOf(manifest: StructureNode): PlaylistChoice[] {
  const out: PlaylistChoice[] = [{ ref: { type: "master" }, node: null }];
  for (const c of manifest.children) {
    const k = c.kind;
    if (k.type === "variant") out.push({ ref: { type: "variant", variant: k.variant }, node: c });
    else if (k.type === "rendition" && k.kind !== "closed_captions") out.push({ ref: { type: "rendition", rendition: k.rendition }, node: c });
  }
  return out;
}

/** Playlist montrée par défaut : la variante ou le rendu analysé, sinon la maître. */
export function defaultPlaylist(manifest: StructureNode): ManifestRef {
  for (const c of manifest.children) {
    const k = c.kind;
    if (k.type === "variant" && k.analyzed) return { type: "variant", variant: k.variant };
    if (k.type === "rendition" && k.analyzed) return { type: "rendition", rendition: k.rendition };
  }
  return { type: "master" };
}

type T = (id: string, args?: Record<string, string | number>) => string;

/**
 * Nom court d'une playlist (« Maître », « 1080p », « 800 kb/s », « Audio fra ») : sélecteur de la
 * vue et position des messages du rapport. Jamais d'URL.
 */
export function playlistName(ref: ManifestRef, manifest: StructureNode | null, t: T, l: "fr" | "en"): string {
  if (ref.type === "master") return isDash(manifest) ? "MPD" : t("manifest-pl-master");
  const node =
    manifest?.children.find((c) =>
      ref.type === "variant"
        ? c.kind.type === "variant" && c.kind.variant === ref.variant
        : c.kind.type === "rendition" && c.kind.rendition === ref.rendition,
    ) ?? null;
  const k = node?.kind;
  if (ref.type === "variant") {
    if (k?.type === "variant") {
      if (k.resolution !== null) return `${k.resolution[1]}p`;
      if (k.bandwidth !== null) return bandwidthLabel(k.bandwidth, l);
    }
    return t("tree-variant", { number: ref.variant });
  }
  if (k?.type === "rendition") {
    const kind = t(`tree-rendition-${k.kind}`);
    return k.language === null ? kind : t("tree-rendition-lang", { kind, language: k.language });
  }
  return t("manifest-pl-rendition", { number: ref.rendition });
}

/** Ligne affichée : ligne du texte (d'origine ou reconstituée), ou en-tête d'un bloc reconstitué. */
export type ShownRow =
  | { type: "line"; line: ManifestLine; at: number; block: number | null }
  | { type: "block"; block: number; segments: number; lines: number; open: boolean };

/** Blocs de lignes reconstituées consécutives : début, fin (exclue), segments. */
export interface Block {
  from: number;
  to: number;
  segments: number;
}

export function blocksOf(lines: readonly ManifestLine[]): Block[] {
  const out: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    if (lines[i]?.kind.type !== "reconstructed") {
      i++;
      continue;
    }
    const from = i;
    const seen = new Set<number>();
    while (i < lines.length) {
      const k = lines[i]?.kind;
      if (k?.type !== "reconstructed") break;
      seen.add(k.segment);
      i++;
    }
    out.push({ from, to: i, segments: seen.size });
  }
  return out;
}

/**
 * Lignes montrées : le texte d'origine toujours ; les lignes reconstituées seulement si `showRecon`,
 * chaque bloc précédé de son en-tête et replié s'il est dans `collapsed` (rang du bloc).
 */
export function shownRows(
  lines: readonly ManifestLine[],
  blocks: readonly Block[],
  showRecon: boolean,
  collapsed: ReadonlySet<number>,
): ShownRow[] {
  const out: ShownRow[] = [];
  let b = 0;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (line === undefined) continue;
    if (line.kind.type === "original") {
      out.push({ type: "line", line, at: i, block: null });
      continue;
    }
    while (b < blocks.length && (blocks[b]?.to ?? 0) <= i) b++;
    const block = blocks[b];
    if (!showRecon || block === undefined) continue;
    const open = !collapsed.has(b);
    if (i === block.from) out.push({ type: "block", block: b, segments: block.segments, lines: block.to - block.from, open });
    if (open) out.push({ type: "line", line, at: i, block: b });
  }
  return out;
}

/** Nom d'une ligne affichée, le même après un repli ou une relecture du texte. */
export function rowName(r: ShownRow): string {
  if (r.type === "block") return `block:${r.block}`;
  const k = r.line.kind;
  return k.type === "original" ? `line:${k.line}` : `segment:${k.segment}:${r.line.text}`;
}

/** Texte d'origine : les lignes du fichier, dans l'ordre, sans aucune ligne reconstituée. */
export function originalText(lines: readonly ManifestLine[]): string {
  return lines
    .filter((l) => l.kind.type === "original")
    .map((l) => l.text)
    .join("\n");
}

/** Morceau coloré d'une ligne : balise, nom d'attribut, ponctuation, valeur ou texte. */
export interface Token {
  text: string;
  kind: "tag" | "attr" | "punct" | "value" | "comment" | "text";
}

/**
 * Coloration d'une ligne HLS (`ManifestView.dc.html`) : balise `#EXT…`, puis attributs
 * `NOM=valeur` ; un commentaire (`#` sans `EXT`) est atténué ; une URI reste du texte. La
 * concaténation des morceaux rend toujours la ligne exacte.
 */
export function tokensOf(line: string): Token[] {
  const hit = TOKEN_CACHE.get(line);
  if (hit !== undefined) return hit;
  const out = scanTokens(line);
  if (TOKEN_CACHE.size >= TOKEN_CACHE_MAX) TOKEN_CACHE.clear();
  TOKEN_CACHE.set(line, out);
  return out;
}

/** Au-delà de cette longueur, une ligne n'est pas colorée (un seul jeton). */
export const TOKENS_MAX_LEN = 8 * 1024;
/** Jetons mémorisés par texte de ligne (lignes visibles, relues à chaque rendu). */
const TOKEN_CACHE = new Map<string, Token[]>();
const TOKEN_CACHE_MAX = 2000;

const isNameChar = (c: number): boolean => (c >= 65 && c <= 90) || (c >= 48 && c <= 57) || c === 45;

/**
 * Découpage d'une ligne, en un seul passage (aucune expression à retour arrière : une ligne
 * hostile, longue, reste en temps linéaire).
 */
function scanTokens(line: string): Token[] {
  if (line === "") return [];
  if (line.length > TOKENS_MAX_LEN) return [{ text: line, kind: line.startsWith("#") ? "comment" : "text" }];
  if (!line.startsWith("#")) return [{ text: line, kind: "text" }];
  // Balise : `#EXT` suivi de [A-Z0-9-]*.
  if (!line.startsWith("#EXT")) return [{ text: line, kind: "comment" }];
  let i = 4;
  while (i < line.length && isNameChar(line.charCodeAt(i))) i++;
  const out: Token[] = [{ text: line.slice(0, i), kind: "tag" }];
  if (line[i] === ":") {
    out.push({ text: ":", kind: "punct" });
    i++;
  }
  if (i === line.length) return out;
  const rest = line.slice(i);
  // Attributs `NOM=valeur` (valeur entre guillemets, ou jusqu'à la virgule), virgule à virgule ;
  // le reste, en valeur.
  let pending = 0;
  let any = false;
  let p = 0;
  while (p < rest.length) {
    let q = p;
    while (q < rest.length && isNameChar(rest.charCodeAt(q))) q++;
    if (q === p || rest[q] !== "=") {
      // Aucun nom ne commence dans [p, q] avec un `=` derrière : reprise après.
      p = q === p ? p + 1 : q;
      continue;
    }
    let v = q + 1;
    if (rest[v] === '"') {
      const close = rest.indexOf('"', v + 1);
      v = close < 0 ? rest.indexOf(",", v) : close + 1;
      if (v < 0) v = rest.length;
    } else {
      const comma = rest.indexOf(",", v);
      v = comma < 0 ? rest.length : comma;
    }
    any = true;
    if (p > pending) out.push({ text: rest.slice(pending, p), kind: "value" });
    out.push({ text: rest.slice(p, q), kind: "attr" }, { text: "=", kind: "punct" });
    if (v > q + 1) out.push({ text: rest.slice(q + 1, v), kind: "value" });
    if (rest[v] === ",") {
      out.push({ text: ",", kind: "punct" });
      v++;
    }
    pending = v;
    p = v;
  }
  if (!any) out.push({ text: rest, kind: "value" });
  else if (pending < rest.length) out.push({ text: rest.slice(pending), kind: "value" });
  return out;
}
