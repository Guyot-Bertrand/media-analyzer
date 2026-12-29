// Disposition des panneaux de l'écran principal (UI.LAYOUT.02, UI.LAYOUT.03) : tailles des
// préférences (en % de leur groupe) et panneaux masqués, traduites en dispositions des deux groupes
// redimensionnables (horizontal : structure, centre, données ; vertical : principal, rapport).
import { DEFAULT_PREFS, type PanelChoices, type PanelHidden, type PanelLayout } from "../../store/prefs";

export type PanelId = keyof PanelHidden;

export const PANEL_IDS: readonly PanelId[] = ["structure", "data", "report"];

/**
 * Largeur de fenêtre (px) en deçà de laquelle l'écran est « portable » (maquette Portable,
 * 1366 × 768) : panneaux repliés par défaut, barre d'outils sans libellés. Entre les deux
 * largeurs des maquettes (1366 et 1920).
 */
export const NARROW_WIDTH = 1600;

/**
 * Hauteur de fenêtre (px) en deçà de laquelle les onglets Syntaxe et Timing gardent leur place pour la fiche et
 * les graphes : octets, rapport et liste des défauts repliés au départ (décision du porteur, 2026-12-27).
 */
export const LOW_HEIGHT = 900;

export interface GroupLayouts {
  horizontal: { structure: number; center: number; data: number };
  vertical: { main: number; report: number };
}

/** Panneaux masqués par défaut : tous sur un écran étroit, aucun sinon. */
export function defaultHidden(narrow: boolean): PanelHidden {
  return { structure: narrow, data: narrow, report: narrow };
}

/**
 * Panneaux masqués montrés : pour chacun, le choix de l'utilisateur s'il en a fait un, sinon le défaut,
 * qui replie aussi le rapport dans les onglets Syntaxe et Timing d'une fenêtre basse.
 */
export function shownHidden(chosen: PanelChoices | null, tab: string | null, at: { narrow: boolean; low: boolean }): PanelHidden {
  const base = defaultHidden(at.narrow);
  return { ...base, ...(at.low && (tab === "syntax" || tab === "timing") ? { report: true } : {}), ...chosen };
}

/** [`shownHidden`] pour la fenêtre telle qu'elle est (hors rendu). */
export function hiddenNow(chosen: PanelChoices | null, tab: string | null): PanelHidden {
  return shownHidden(chosen, tab, { narrow: window.innerWidth < NARROW_WIDTH, low: window.innerHeight < LOW_HEIGHT });
}

/**
 * Largeur par défaut du panneau Structure sur un écran étroit (%) : 280 px à 1366 px, ceux de la
 * maquette, au lieu des 200 px de la part prévue pour 1920 px.
 */
const NARROW_STRUCTURE = 21;

/** L'utilisateur n'a pas réglé la largeur du panneau Structure (la part par défaut y est encore). */
const structureUnset = (layout: PanelLayout): boolean => layout.structure === DEFAULT_PREFS.layout.structure;

/** Tailles montrées : celles des préférences, la largeur de Structure adaptée à un écran étroit. */
export function shownLayout(layout: PanelLayout, narrow: boolean): PanelLayout {
  return narrow && structureUnset(layout) ? { ...layout, structure: NARROW_STRUCTURE } : layout;
}

/**
 * Tailles que l'utilisateur a choisies parmi celles des groupes : la largeur adaptée à l'écran étroit
 * que [`shownLayout`] montre n'en est pas une (un autre panneau redimensionné ne la retient pas).
 */
export function chosenSizes(
  layout: PanelLayout,
  sizes: Partial<Record<PanelId, number>>,
  narrow: boolean,
): Partial<Record<PanelId, number>> {
  const { structure, ...others } = sizes;
  const adapted = narrow && structureUnset(layout) && structure !== undefined && Math.abs(structure - NARROW_STRUCTURE) < 0.05;
  return adapted ? others : sizes;
}

/** Dispositions des deux groupes ; un panneau masqué y vaut 0, le centre prend le reste. */
export function layoutFor(layout: PanelLayout, hidden: PanelHidden): GroupLayouts {
  const structure = hidden.structure ? 0 : layout.structure;
  const data = hidden.data ? 0 : layout.data;
  const report = hidden.report ? 0 : layout.report;
  return {
    horizontal: { structure, center: 100 - structure - data, data },
    vertical: { main: 100 - report, report },
  };
}

/** Taille arrondie au centième de pour cent (les groupes rendent des flottants). */
const round = (v: number): number => Math.round(v * 100) / 100;

/** Taille en deçà de laquelle un panneau tiré à la main est tenu pour masqué (%). */
const COLLAPSED = 0.5;

/**
 * Préférences après un redimensionnement fait par l'utilisateur : un panneau ramené à rien est
 * masqué (sa taille précédente gardée), un panneau masqué rouvert par son séparateur est réaffiché.
 * `shown` : panneaux masqués à l'écran ; seul un état changé par le geste devient un choix.
 */
export function afterUserResize(
  layout: PanelLayout,
  chosen: PanelChoices | null,
  shown: PanelHidden,
  sizes: Partial<Record<PanelId, number>>,
): { layout: PanelLayout; hidden: PanelChoices | null } {
  const nextLayout = { ...layout };
  let hidden = chosen;
  for (const id of PANEL_IDS) {
    const size = sizes[id];
    if (size === undefined) continue;
    const folded = size < COLLAPSED;
    if (!folded) nextLayout[id] = round(size);
    if (folded !== shown[id]) hidden = { ...hidden, [id]: folded };
  }
  return { layout: nextLayout, hidden };
}
