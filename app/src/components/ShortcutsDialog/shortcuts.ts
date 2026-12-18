// Liste des raccourcis du dialogue « Raccourcis clavier » : tirée des constantes du code qui
// câblent les touches (`BUTTON_KEYS`, `PANEL_SHORTCUTS`, …), jamais recopiée ; une touche changée
// là l'est ici.
import { ALT_TABS } from "../Tabs/Tabs";
import { SETTINGS_SHORTCUT } from "../SettingsDialog/settingsFlow";
import { BUTTON_KEYS, GOTO_SHORTCUT, NEXT_ISSUE_SHORTCUT, PREV_ISSUE_SHORTCUT, type ButtonId } from "../ThumbnailBar/NavButton";
import { OPEN_SHORTCUT, PANEL_SHORTCUTS } from "../TitleBar/TitleBar";
import type { PanelId } from "../AppShell/layout";

/** Une ligne : identifiant du libellé, touches en notation de `useShortcuts` ou clé de leur libellé. */
export interface ShortcutRow {
  labelId: string;
  /** Notation de `useShortcuts` (« Shift+F8 » : la touche Maj se dit dans la langue). */
  keys?: string;
  /** Clé du libellé des touches quand la notation s'affiche autrement (« ← »). */
  keysLabelId?: string;
}

export interface ShortcutGroup {
  titleId: string;
  rows: ShortcutRow[];
}

/** Libellé de chaque bouton de navigation (clés citées entières). */
const NAV_LABELS: Record<ButtonId, string> = {
  first: "nav-first",
  prev_intra: "nav-prev-intra",
  prev: "nav-prev",
  next: "nav-next",
  next_intra: "nav-next-intra",
  last: "nav-last",
};

const PANEL_LABELS: Record<PanelId, string> = {
  structure: "panel-structure",
  report: "panel-report",
  data: "panel-data",
};

export function shortcutGroups(): ShortcutGroup[] {
  return [
    {
      titleId: "shortcuts-group-nav",
      rows: [
        ...(Object.keys(BUTTON_KEYS) as ButtonId[]).map((id) => ({
          labelId: NAV_LABELS[id],
          keys: BUTTON_KEYS[id].keys,
          keysLabelId: BUTTON_KEYS[id].label,
        })),
        { labelId: "tb-goto", keys: GOTO_SHORTCUT },
        { labelId: "tb-prev-error", keys: PREV_ISSUE_SHORTCUT },
        { labelId: "tb-next-error", keys: NEXT_ISSUE_SHORTCUT },
      ],
    },
    {
      titleId: "shortcuts-group-screen",
      rows: [
        { labelId: "tb-open", keys: OPEN_SHORTCUT },
        { labelId: "settings", keys: SETTINGS_SHORTCUT },
        ...(Object.keys(PANEL_SHORTCUTS) as PanelId[]).map((id) => ({
          labelId: PANEL_LABELS[id],
          keys: PANEL_SHORTCUTS[id],
        })),
        { labelId: "shortcuts-tabs", keys: `Alt+1…${ALT_TABS}` },
      ],
    },
  ];
}
