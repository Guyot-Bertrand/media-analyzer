// Ouverture de la fenêtre des réglages, commune à l'accueil et à l'écran principal : bouton
// « Réglages » de la barre d'outils et Ctrl+, , sur la section de la vue courante (SET.PANEL.01).
// Le dialogue est modal : `open` rend l'écran derrière inerte (et tait ses raccourcis).
import { createContext, useContext, useState, type JSX, type ReactNode } from "react";
import { SettingsDialog, type SettingsSection } from "./SettingsDialog";

/** Raccourci des réglages. */
export const SETTINGS_SHORTCUT = "Ctrl+,";

export interface SettingsFlow {
  /** Affiche les réglages sur `section` (par défaut : Affichage). */
  openSettings: (section?: SettingsSection) => void;
  /** Les réglages sont affichés. */
  open: boolean;
}

const SettingsFlowContext = createContext<SettingsFlow | null>(null);

export function useSettingsFlow(): SettingsFlow {
  const flow = useContext(SettingsFlowContext);
  if (flow === null) throw new Error("useSettingsFlow hors d'un SettingsFlowProvider");
  return flow;
}

/** Réglages de l'application, `null` hors d'un `SettingsFlowProvider` (composant montré seul). */
export function useOptionalSettingsFlow(): SettingsFlow | null {
  return useContext(SettingsFlowContext);
}

/** Section liée à l'onglet de la vue courante : Transport et Débits ⇒ TR 101 290, Syntaxe (la fiche en clair) ⇒ Conformité vidéo, Timing ⇒ Timing et buffers, Segments, Manifeste et Variantes ⇒ OTT, Boîtes ⇒ MP4, etc. */
export function sectionOfTab(tab: string | null): SettingsSection {
  switch (tab) {
    case "transport":
    case "bitrate":
      return "tr101290";
    case "video":
      return "video";
    case "syntax":
      return "conformance";
    case "timing":
      return "timing";
    case "segments":
    case "manifest":
    case "variants":
      return "ott";
    case "boxes":
      return "mp4";
    default:
      return "display";
  }
}

export function SettingsFlowProvider({ children }: { children: ReactNode }): JSX.Element {
  const [section, setSection] = useState<SettingsSection | null>(null);
  const value: SettingsFlow = { openSettings: (s = "display") => setSection(s), open: section !== null };
  return (
    <SettingsFlowContext.Provider value={value}>
      {children}
      {section !== null && <SettingsDialog initialSection={section} onClose={() => setSection(null)} />}
    </SettingsFlowContext.Provider>
  );
}
