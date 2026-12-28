// Onglets contextuels de la vue centrale (UI.TABS.01) : registre de règles, chacune donnant un
// onglet et les genres de sélection qui le montrent. Les onglets futurs (PTS/DTS, audio,
// sous-titres…, HANDOFF §6) s'ajoutent au registre sans toucher à la barre.

export interface TabSpec {
  id: "video" | "syntax" | "transport" | "bitrate" | "timing" | "segments" | "manifest" | "variants" | "boxes" | (string & {});
  /** Identifiant Fluent du libellé ; l'infobulle est `<labelId>-tip`, sauf `tipId`. */
  labelId: string;
  /** Infobulle propre à la source (Segments d'un fMP4 local : ses fragments, pas une variante). */
  tipId?: string;
  available: boolean;
}

/** Genre de la sélection de l'arbre ; `null` : aucun fichier ouvert. */
export type SelectionKind = "video" | "audio" | "data" | "program" | "ts" | null;

/** Règle du registre : l'onglet, montré quand la sélection est d'un des genres cités. */
export interface TabRule {
  spec: TabSpec;
  kinds: readonly Exclude<SelectionKind, null>[];
}

const EVERY: TabRule["kinds"] = ["video", "audio", "data", "program", "ts"];

/** Onglets d'un flux : Vidéo, Syntaxe et Timing pour une vidéo, Transport et Débits partout. */
export const MVP_TABS: readonly TabRule[] = [
  { spec: { id: "video", labelId: "tab-video", available: true }, kinds: ["video"] },
  { spec: { id: "syntax", labelId: "tab-syntax", available: true }, kinds: ["video"] },
  { spec: { id: "transport", labelId: "tab-transport", available: true }, kinds: EVERY },
  { spec: { id: "bitrate", labelId: "tab-bitrate", available: true }, kinds: EVERY },
  { spec: { id: "timing", labelId: "tab-timing", available: true }, kinds: ["video"] },
];

/**
 * Onglets d'un manifeste (UI.SEG.TAB.01, UI.MANIFEST.01, HANDOFF §M8) : table des segments, texte
 * du manifeste et synthèse des variantes.
 */
export const OTT_TABS: { segments: TabSpec; manifest: TabSpec; variants: TabSpec } = {
  segments: { id: "segments", labelId: "tab-segments", available: true },
  manifest: { id: "manifest", labelId: "tab-manifest", available: true },
  variants: { id: "variants", labelId: "tab-variants", available: true },
};

/**
 * Onglet Boîtes (M8b, UI.BOX.01, `Main.dc.html`) : arbre des boîtes du fichier (`BoxScopeRef::File`)
 * d'un MP4 non fragmenté, d'un fMP4 local et d'un fragment seul ; une variante fMP4 n'en a pas
 * (arbre dans le détail du segment).
 */
export const BOXES_TAB: TabSpec = { id: "boxes", labelId: "tab-boxes", available: true };

/**
 * Manifeste ouvert : `analyzed` si une variante ou un rendu est analysé (session prête). `null` : pas
 * de manifeste (fichier local).
 */
export interface OttTabs {
  analyzed: boolean;
  /**
   * Variante ou Representation dont le moteur ne lit que la table des segments, ni trames ni
   * paquets : audio d'un MPD (DASH.VAR.03), ou vidéo sans média lisible (index illisible, plan
   * refusé, aucun segment). Aucun onglet de flux (Transport et Débits n'auraient rien à montrer) :
   * Segments est le premier, donc celui qui s'ouvre.
   */
  tableOnly?: boolean;
  /** Le manifeste est un MPD : infobulle propre de l'onglet Manifeste. */
  dash?: boolean;
}

/**
 * Source ISO BMFF (M8b, `Main.dc.html`) : `mp4` (MP4/MOV non fragmenté), `fmp4` (MP4 fragmenté
 * local : onglet Segments, un fragment par ligne), `fragment` (`.m4s` ouvert seul : Vidéo et Syntaxe),
 * `cmaf` (variante fMP4 d'un manifeste : onglets du manifeste, ordre de M8a). `null` : un TS.
 */
export type TabSource = "mp4" | "fmp4" | "fragment" | "cmaf";

/**
 * Onglet ouvert par défaut d'une source ; `null` : le premier disponible. Toujours `null` : un MP4
 * ou un fMP4 « s'ouvre comme un TS » (spec M8 §3.4), sur la vue Vidéo (Ruling 45 ; l'onglet
 * Transport de `Main.dc.html` n'est que l'état d'aperçu de la maquette). Un MP4 audio seul, sans
 * onglet Vidéo, s'ouvre ainsi sur Transport.
 */
export function defaultTabFor(source: TabSource | null): TabSpec["id"] | null {
  void source;
  return null;
}

/**
 * Onglets montrés pour la sélection, dans l'ordre du registre. Sans fichier ouvert : les onglets
 * du MVP, tous indisponibles. Manifeste sans variante analysée : Variantes (ouvert par défaut)
 * puis Manifeste (`M8Variantes`) ; avec une variante ou un rendu analysé : ceux de la sélection,
 * puis Segments, Manifeste (l'ordre de `Main.dc.html`) et Variantes (Ruling 28 : gardé après
 * l'analyse). Source ISO BMFF (`source`) : Boîtes après ceux de la sélection (après Segments pour
 * un fMP4 local), Vidéo, Syntaxe et Boîtes pour un fragment seul ; une variante fMP4 suit le
 * manifeste.
 */
export function tabsFor(
  selection: { kind: SelectionKind },
  rules: readonly TabRule[] = MVP_TABS,
  ott: OttTabs | null = null,
  source: TabSource | null = null,
): TabSpec[] {
  const kind = selection.kind;
  if (ott !== null) {
    const manifest = ott.dash === true ? { ...OTT_TABS.manifest, tipId: "tab-manifest-dash-tip" } : { ...OTT_TABS.manifest };
    if (!ott.analyzed || kind === null) return [{ ...OTT_TABS.variants }, manifest];
    const base = ott.tableOnly === true ? [] : rules.filter((r) => r.kinds.includes(kind)).map((r) => ({ ...r.spec }));
    return [...base, { ...OTT_TABS.segments }, manifest, { ...OTT_TABS.variants }];
  }
  if (kind === null) return MVP_TABS.map((r) => ({ ...r.spec, available: false }));
  // Fragment seul : Vidéo et Syntaxe, quelle que soit la sélection (sans segment d'initialisation,
  // la vue Vidéo dit ce qui manque). Pas de Timing : quelques secondes sans heure d'arrivée ni début de
  // fichier ne montrent ni marge, ni pente, ni buffer (Main.dc.html).
  if (source === "fragment") {
    return [...MVP_TABS.filter((r) => r.spec.id === "video" || r.spec.id === "syntax").map((r) => ({ ...r.spec })), { ...BOXES_TAB }];
  }
  const base = rules.filter((r) => r.kinds.includes(kind)).map((r) => ({ ...r.spec }));
  if (source === "fmp4") return [...base, { ...OTT_TABS.segments, tipId: "tab-segments-fmp4-tip" }, { ...BOXES_TAB }];
  return source === "mp4" ? [...base, { ...BOXES_TAB }] : base;
}
