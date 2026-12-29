// Liste des raccourcis du dialogue « Raccourcis clavier » : tirée des constantes du code qui
// câblent les touches (`BUTTON_KEYS`, `PANEL_SHORTCUTS`, …), jamais recopiée ; une touche changée
// là l'est ici (le test de la coque compare ces touches à toutes celles passées à `useShortcuts`).
import { ALT_TABS } from "../Tabs/Tabs";
import { SETTINGS_SHORTCUT } from "../SettingsDialog/settingsFlow";
import { BUTTON_KEYS, GOTO_SHORTCUT, NEXT_ISSUE_SHORTCUT, PREV_ISSUE_SHORTCUT, type ButtonId } from "../ThumbnailBar/NavButton";
import { OPEN_SHORTCUT, OPEN_URL_SHORTCUT, PANEL_SHORTCUTS } from "../TitleBar/TitleBar";
import type { PanelId } from "../AppShell/layout";
import { EXPORT_SHORTCUT } from "../ReportTable/ReportTable";
import { SYNTAX_SHORTCUTS } from "../SyntaxView/SyntaxView";
import { ROW_SHORTCUTS } from "../VideoSheet/SheetRow";
import { TIMING_SHORTCUTS } from "../TimingView/Toolbar";
import { VIDEO_SHORTCUTS } from "../VideoView/VideoView";
import { BOX_SHORTCUTS } from "../BoxTree/BoxTree";
import { INIT_SHORTCUT, USE_INIT_SHORTCUT } from "../FragmentInitPrompt/FragmentInitPrompt";

/** Une ligne : identifiant du libellé et toutes les notations liées (`useShortcuts`, alias compris). */
export interface ShortcutRow {
  labelId: string;
  /** Notations de `useShortcuts` ; la première est celle qui s'affiche, sauf `shown`. */
  keys: string[];
  /** Clé du libellé des touches quand la notation s'affiche autrement (« ← »). */
  keysLabelId?: string;
  /** Affichage groupé de plusieurs notations (« Alt+1…9 »). */
  shown?: string;
  /** Touche liée par la ligne qui a le focus, pas par `useShortcuts`. */
  ofRow?: true;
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
          keys: [BUTTON_KEYS[id].keys],
          keysLabelId: BUTTON_KEYS[id].label,
        })),
        { labelId: "tb-goto", keys: [GOTO_SHORTCUT] },
        { labelId: "tb-prev-error", keys: [PREV_ISSUE_SHORTCUT] },
        { labelId: "tb-next-error", keys: [NEXT_ISSUE_SHORTCUT] },
      ],
    },
    {
      titleId: "shortcuts-group-screen",
      rows: [
        { labelId: "tb-open", keys: [OPEN_SHORTCUT] },
        { labelId: "menu-file-open-url", keys: [OPEN_URL_SHORTCUT] },
        { labelId: "settings", keys: [SETTINGS_SHORTCUT] },
        ...(Object.keys(PANEL_SHORTCUTS) as PanelId[]).map((id) => ({
          labelId: PANEL_LABELS[id],
          keys: [PANEL_SHORTCUTS[id]],
        })),
        {
          labelId: "shortcuts-tabs",
          keys: Array.from({ length: ALT_TABS }, (_, i) => `Alt+${i + 1}`),
          shown: `Alt+1…${ALT_TABS}`,
        },
        // Fragment ouvert seul sans segment d'initialisation (M8b) : Entrée hors d'un bouton.
        { labelId: "shortcuts-frag-init", keys: [INIT_SHORTCUT] },
        { labelId: "shortcuts-frag-init-use", keys: [USE_INIT_SHORTCUT], keysLabelId: "key-enter" },
      ],
    },
    {
      titleId: "shortcuts-group-video",
      rows: [
        { labelId: "video-zoom-in", keys: [VIDEO_SHORTCUTS.zoomIn, VIDEO_SHORTCUTS.zoomInShift, VIDEO_SHORTCUTS.zoomInEquals] },
        { labelId: "video-zoom-out", keys: [VIDEO_SHORTCUTS.zoomOut] },
        { labelId: "video-zoom-fit", keys: [VIDEO_SHORTCUTS.fit] },
        { labelId: "video-y-tip", keys: [VIDEO_SHORTCUTS.planeY] },
        { labelId: "video-u-tip", keys: [VIDEO_SHORTCUTS.planeU] },
        { labelId: "video-v-tip", keys: [VIDEO_SHORTCUTS.planeV] },
        { labelId: "video-slices", keys: [VIDEO_SHORTCUTS.slices] },
        { labelId: "video-tiles", keys: [VIDEO_SHORTCUTS.tiles] },
        { labelId: "shortcuts-video-alpha-up", keys: [VIDEO_SHORTCUTS.alphaUp] },
        { labelId: "shortcuts-video-alpha-down", keys: [VIDEO_SHORTCUTS.alphaDown] },
      ],
    },
    {
      titleId: "shortcuts-group-syntax",
      rows: [
        { labelId: "syntax-base", keys: [SYNTAX_SHORTCUTS.base] },
        { labelId: "syntax-search", keys: [SYNTAX_SHORTCUTS.search] },
        { labelId: "shortcuts-syntax-next", keys: [SYNTAX_SHORTCUTS.next] },
        { labelId: "syntax-expand", keys: [SYNTAX_SHORTCUTS.expand] },
        { labelId: "syntax-collapse", keys: [SYNTAX_SHORTCUTS.collapse, SYNTAX_SHORTCUTS.collapseAlt] },
        { labelId: "syntax-hex", keys: [SYNTAX_SHORTCUTS.hex] },
        { labelId: "syntax-raw", keys: [SYNTAX_SHORTCUTS.raw] },
        { labelId: "shortcuts-sheet-field", keys: [ROW_SHORTCUTS.field], ofRow: true },
        { labelId: "shortcuts-sheet-message", keys: [ROW_SHORTCUTS.message], ofRow: true },
      ],
    },
    {
      // Onglet Timing : actifs quand il est affiché.
      titleId: "shortcuts-group-timing",
      rows: [
        { labelId: "timing-zoom-in", keys: [TIMING_SHORTCUTS.zoomIn, TIMING_SHORTCUTS.zoomInShift, TIMING_SHORTCUTS.zoomInEquals] },
        { labelId: "timing-zoom-out", keys: [TIMING_SHORTCUTS.zoomOut] },
        { labelId: "timing-zoom-all-label", keys: [TIMING_SHORTCUTS.all] },
      ],
    },
    {
      // Vue Boîtes (F21) : actifs seulement avec le focus dans la vue (Ctrl+G y ouvre son « Aller à »).
      titleId: "shortcuts-group-boxes",
      rows: [
        { labelId: "box-search", keys: [BOX_SHORTCUTS.search] },
        { labelId: "box-search-next", keys: [BOX_SHORTCUTS.next] },
        { labelId: "box-search-prev", keys: [BOX_SHORTCUTS.prev] },
        { labelId: "shortcuts-boxes-goto", keys: [BOX_SHORTCUTS.goto] },
        { labelId: "shortcuts-boxes-fold", keys: [BOX_SHORTCUTS.fold], keysLabelId: "key-left" },
        { labelId: "shortcuts-boxes-unfold", keys: [BOX_SHORTCUTS.unfold], keysLabelId: "key-right" },
        { labelId: "box-page-prev", keys: [BOX_SHORTCUTS.pagePrev], keysLabelId: "key-page-up" },
        { labelId: "box-page-next", keys: [BOX_SHORTCUTS.pageNext], keysLabelId: "key-page-down" },
        { labelId: "shortcuts-boxes-image", keys: [BOX_SHORTCUTS.image], keysLabelId: "key-enter" },
        { labelId: "shortcuts-boxes-map", keys: [BOX_SHORTCUTS.map] },
      ],
    },
    {
      titleId: "shortcuts-group-report",
      rows: [{ labelId: "report-export", keys: [EXPORT_SHORTCUT] }],
    },
  ];
}
