// Disposition des panneaux de l'écran principal (UI.LAYOUT.02, UI.LAYOUT.03) : tailles des
// préférences (en % de leur groupe) et panneaux masqués, traduites en dispositions des deux groupes
// redimensionnables (horizontal : structure, centre, données ; vertical : principal, rapport).
import type { PanelHidden, PanelLayout } from "../../store/prefs";

export type PanelId = keyof PanelHidden;

export const PANEL_IDS: readonly PanelId[] = ["structure", "data", "report"];

/**
 * Largeur de fenêtre (px) en deçà de laquelle l'écran est « portable » (maquette Portable,
 * 1366 × 768) : panneaux repliés par défaut, barre d'outils sans libellés. Entre les deux
 * largeurs des maquettes (1366 et 1920).
 */
export const NARROW_WIDTH = 1600;

export interface GroupLayouts {
  horizontal: { structure: number; center: number; data: number };
  vertical: { main: number; report: number };
}

/** Panneaux masqués par défaut : tous sur un écran étroit, aucun sinon. */
export function defaultHidden(narrow: boolean): PanelHidden {
  return { structure: narrow, data: narrow, report: narrow };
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
 */
export function afterUserResize(
  layout: PanelLayout,
  hidden: PanelHidden,
  sizes: Partial<Record<PanelId, number>>,
): { layout: PanelLayout; hidden: PanelHidden } {
  const nextLayout = { ...layout };
  const nextHidden = { ...hidden };
  for (const id of PANEL_IDS) {
    const size = sizes[id];
    if (size === undefined) continue;
    if (size < COLLAPSED) {
      nextHidden[id] = true;
    } else {
      nextHidden[id] = false;
      nextLayout[id] = round(size);
    }
  }
  return { layout: nextLayout, hidden: nextHidden };
}
