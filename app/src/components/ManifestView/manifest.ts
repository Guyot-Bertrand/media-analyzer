// Modèle de la vue Manifeste (UI.MANIFEST.01, HLS.RECON.07) : playlists du manifeste (maître,
// variantes, rendus), lignes affichées (texte d'origine numéroté, blocs de lignes reconstituées
// repliables et masquables) et coloration des balises HLS. Le texte n'est jamais modifié ; seuls
// les identifiants des URI (`user:pass@`) sont masqués à l'affichage et à la copie.
import type { ManifestLine, ManifestRef, StructureNode } from "@contract";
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
  if (ref.type === "master") return t("manifest-pl-master");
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

/** Texte d'origine : les lignes du fichier, dans l'ordre, sans aucune ligne reconstituée. */
export function originalText(lines: readonly ManifestLine[], show: (text: string) => string): string {
  return lines
    .filter((l) => l.kind.type === "original")
    .map((l) => show(l.text))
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
  if (!line.startsWith("#")) return line === "" ? [] : [{ text: line, kind: "text" }];
  const m = /^(#EXT[A-Z0-9-]*)(:?)(.*)$/.exec(line);
  if (m === null) return [{ text: line, kind: "comment" }];
  const out: Token[] = [{ text: m[1] ?? "", kind: "tag" }];
  if (m[2] !== "") out.push({ text: m[2] ?? "", kind: "punct" });
  const rest = m[3] ?? "";
  const re = /([A-Z0-9-]+)=("[^"]*"|[^,]*)(,?)/g;
  let last = 0;
  let any = false;
  for (let mm = re.exec(rest); mm !== null; mm = re.exec(rest)) {
    if (mm[0] === "") {
      re.lastIndex++;
      continue;
    }
    any = true;
    if (mm.index > last) out.push({ text: rest.slice(last, mm.index), kind: "value" });
    out.push({ text: mm[1] ?? "", kind: "attr" }, { text: "=", kind: "punct" });
    if ((mm[2] ?? "") !== "") out.push({ text: mm[2] ?? "", kind: "value" });
    if ((mm[3] ?? "") !== "") out.push({ text: mm[3] ?? "", kind: "punct" });
    last = re.lastIndex;
  }
  if (!any) {
    if (rest !== "") out.push({ text: rest, kind: "value" });
  } else if (last < rest.length) out.push({ text: rest.slice(last), kind: "value" });
  return out;
}
