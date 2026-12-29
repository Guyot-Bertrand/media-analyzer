// Barre de titre (TitleBar.dc.html) : logo, menus, fichier ouvert ; barre d'outils : ouverture
// (dialogue d'ouverture), actions sur le fichier, bascules des panneaux, réglages. Sur un écran
// étroit, les boutons perdent leur libellé (maquette Portable). Sans fichier (accueil), les actions
// sur le fichier sont inactives. Au premier plan (binaire installé, `Host.info`), le menu Fichier
// propose « Quitter l'application ». « Aller à » et erreur précédente / suivante passent par la barre de
// vignettes ; réglages (fenêtre des réglages) ; « Exporter la vue » ouvre un menu (contenu de la vue,
// structure, données de l'image) préparé par la coque, inactif avec sa raison quand rien n'est à
// exporter ; « Récents » ouvre la liste des fichiers récents de l'accueil dans un panneau ;
// menus Analyse (lancer, interrompre) et Aide (raccourcis, version) ; « Exporter un diagnostic… » aux menus
// Fichier et Aide, inactif avec sa raison sans fichier ouvert.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useQuit } from "../../store/context";
import type { PanelHidden } from "../../store/prefs";
import type { PanelId } from "../AppShell/layout";
import { Tooltip } from "../Tooltip/Tooltip";
import { Icon, Logo, type IconName } from "./icons";
import { GOTO_SHORTCUT, NEXT_ISSUE_SHORTCUT, PREV_ISSUE_SHORTCUT } from "../ThumbnailBar/NavButton";
import { ErrorDialog } from "../ErrorDialog/ErrorDialog";
import { HelpMenu } from "./HelpMenu";
import { Menu, type MenuItem } from "./Menu";
import { RecentMenu } from "./RecentMenu";
import { useAnalysisMenu } from "./useAnalysisMenu";
import "./TitleBar.css";

/** Raccourci de chaque bascule de panneau (Ctrl+1/2/3 : structure, rapport, données — maquettes). */
export const PANEL_SHORTCUTS: Record<PanelId, string> = {
  structure: "Ctrl+1",
  report: "Ctrl+2",
  data: "Ctrl+3",
};

/** Raccourci du champ d'ouverture. */
export const OPEN_SHORTCUT = "Ctrl+O";

/** Raccourci de « Ouvrir une URL… » (UI.URL.01). */
export const OPEN_URL_SHORTCUT = "Ctrl+U";

const PANEL_ICONS: Record<PanelId, IconName> = { structure: "structure", data: "data", report: "report" };

/** Bouton de la barre d'outils : icône, libellé (sauf écran étroit), infobulle. */
function ToolButton({
  icon,
  labelId,
  shortcut,
  compact,
  primary = false,
  disabled = false,
  focusAfterDialog = false,
  testId,
  onClick,
}: {
  icon: IconName;
  labelId: string;
  shortcut?: string;
  compact: boolean;
  primary?: boolean;
  disabled?: boolean;
  /** Reprend le focus quand un dialogue d'ouverture se ferme sans autre cible. */
  focusAfterDialog?: boolean;
  testId?: string;
  onClick?: (() => void) | undefined;
}): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t(`${labelId}-tip`)} {...(shortcut === undefined ? {} : { shortcut })}>
      <button
        type="button"
        className={primary ? "tool-button tool-button-primary" : "tool-button"}
        aria-label={t(labelId)}
        // Inactif mais focalisable : l'infobulle reste lisible au survol et au clavier.
        aria-disabled={disabled || undefined}
        data-open-focus={focusAfterDialog || undefined}
        data-testid={testId}
        onClick={disabled ? undefined : onClick}
      >
        <Icon name={icon} />
        {!compact && <span>{t(labelId)}</span>}
      </button>
    </Tooltip>
  );
}

export function TitleBar({
  compact,
  hidden,
  onTogglePanel,
  onOpen,
  onOpenUrl,
  onOpenRecent,
  onCloseFile,
  file,
  opening = null,
  navigation,
  onSettings,
  exportMenu,
  onDiagnostic = null,
}: {
  compact: boolean;
  hidden: PanelHidden;
  onTogglePanel: (id: PanelId) => void;
  /** Dialogue d'ouverture. */
  onOpen: () => void;
  /** Boîte « Ouvrir une URL » (entrée du menu Fichier, Ctrl+U). */
  onOpenUrl: () => void;
  /** Ouvre un fichier ou une URL récents (panneau « Récents »). */
  onOpenRecent: (path: string) => void;
  /** Ferme le fichier ouvert (entrée du menu Fichier, avec un fichier). */
  onCloseFile: () => void;
  /** Fichier ouvert : nom et chemin complet. */
  file: { name: string; path: string } | null;
  /**
   * Chemin en cours d'ouverture depuis l'écran principal : dit à la place du fichier (la session
   * précédente est fermée, la nouvelle pas encore prête).
   */
  opening?: string | null;
  /** Navigation (« Aller à », erreurs) ; `null` sans image courante : boutons inactifs. */
  navigation: { goto: () => void; nextError: () => void; prevError: () => void } | null;
  /** Fenêtre des réglages (sur la section de la vue courante). */
  onSettings: () => void;
  /**
   * Menu « Exporter la vue » : entrées, infobulle du bouton ; sans entrée, bouton inactif et
   * l'infobulle dit pourquoi. Absent : inactif, aucun fichier ouvert.
   */
  exportMenu?: { items: MenuItem[]; tip: string };
  /** Export de diagnostic ; `null` : aucune session à décrire. */
  onDiagnostic?: (() => void) | null;
}): JSX.Element {
  const t = useT();
  const foreground = useApp((s) => s.hostInfo?.mode === "foreground" || s.hostInfo?.mode === "window");
  const quit = useQuit();
  const analysis = useAnalysisMenu();
  const dir = file === null ? "" : file.path.slice(0, file.path.length - file.name.length);
  const diagnostic: MenuItem = {
    id: "diagnostic",
    label: t("menu-diagnostic"),
    tip: t(onDiagnostic === null ? "menu-diagnostic-none-tip" : "menu-diagnostic-tip"),
    disabled: onDiagnostic === null,
    run: () => onDiagnostic?.(),
  };
  // Ordre des maquettes et des raccourcis : structure, rapport, données.
  const panels: PanelId[] = ["structure", "report", "data"];

  return (
    <header className="titlebar">
      <div className="titlebar-top">
        <div className="titlebar-brand">
          <Logo />
          <span>{t("app-name")}</span>
        </div>
        <nav aria-label={t("menu-label")} className="titlebar-menus">
          <Menu
            label={t("menu-file")}
            tip={t("menu-file-tip")}
            items={[
              { id: "open", label: t("tb-open"), tip: t("tb-open-tip"), shortcut: OPEN_SHORTCUT, run: onOpen },
              {
                id: "open-url",
                label: t("menu-file-open-url"),
                tip: t("menu-file-open-url-tip"),
                shortcut: OPEN_URL_SHORTCUT,
                run: onOpenUrl,
              },
              // Pendant une ouverture, le fichier montré va être remplacé : rien à fermer.
              ...(file === null || opening !== null
                ? []
                : [{ id: "close", label: t("menu-file-close"), tip: t("menu-file-close-tip"), run: onCloseFile }]),
              diagnostic,
              ...(foreground ? [{ id: "quit", label: t("menu-file-quit"), tip: t("menu-file-quit-tip"), run: quit }] : []),
            ]}
          />
          <Menu
            label={t("menu-view")}
            tip={t("menu-view-tip")}
            items={panels.map((id) => ({
              id,
              label: t(`panel-${id}`),
              tip: t(`panel-${id}-tip`),
              shortcut: PANEL_SHORTCUTS[id],
              checked: !hidden[id],
              run: () => onTogglePanel(id),
            }))}
          />
          <Menu label={t("menu-analysis")} tip={t("menu-analysis-tip")} items={analysis.items} />
          {analysis.failure !== null && <ErrorDialog error={analysis.failure} onClose={analysis.dismissFailure} />}
          <HelpMenu diagnostic={diagnostic} />
        </nav>
        <div className="titlebar-spacer" />
        {opening !== null ? (
          <div className="titlebar-file titlebar-opening" role="status" data-testid="titlebar-opening">
            {/* Texte dans un élément à lui : la coupure (…) d'un chemin long s'applique. */}
            <span className="titlebar-opening-text" translate="no">
              {t("titlebar-opening", { path: opening })}
            </span>
          </div>
        ) : file !== null && (
          <Tooltip content={t("file-tip", { path: file.path })}>
            <div className="titlebar-file" tabIndex={0}>
              <span className="titlebar-file-name mono" translate="no">
                {file.name}
              </span>
              {dir !== "" && (
                <span className="titlebar-file-dir" translate="no">
                  {dir}
                </span>
              )}
            </div>
          </Tooltip>
        )}
      </div>

      <div role="toolbar" aria-label={t("toolbar-label")} className="toolbar">
        <ToolButton
          icon="open"
          labelId="tb-open"
          shortcut={OPEN_SHORTCUT}
          compact={compact}
          primary
          focusAfterDialog={file !== null}
          testId="toolbar-open"
          onClick={onOpen}
        />
        <RecentMenu compact={compact} onOpen={onOpenRecent} />
        <div aria-hidden="true" className="toolbar-divider" />
        <Menu
          label={t("tb-export")}
          tip={exportMenu?.tip ?? t("tb-export-none-tip")}
          items={exportMenu?.items ?? []}
          trigger={{
            className: "tool-button",
            testId: "toolbar-export",
            content: (
              <>
                <Icon name="export" />
                {!compact && <span>{t("tb-export")}</span>}
              </>
            ),
          }}
        />
        <ToolButton icon="goto" labelId="tb-goto" shortcut={GOTO_SHORTCUT} compact={compact} disabled={navigation === null} onClick={navigation?.goto} />
        <ToolButton
          icon="prevError"
          labelId="tb-prev-error"
          shortcut={PREV_ISSUE_SHORTCUT}
          compact={compact}
          disabled={navigation === null}
          onClick={navigation?.prevError}
        />
        <ToolButton
          icon="nextError"
          labelId="tb-next-error"
          shortcut={NEXT_ISSUE_SHORTCUT}
          compact={compact}
          disabled={navigation === null}
          onClick={navigation?.nextError}
        />
        <div className="titlebar-spacer" />
        <div role="group" aria-label={t("panels-label")} className="panel-toggles">
          {panels.map((id) => (
            <Tooltip key={id} content={t(`panel-${id}-tip`)} shortcut={PANEL_SHORTCUTS[id]}>
              <button
                type="button"
                className="panel-toggle"
                aria-label={t(`panel-${id}`)}
                aria-pressed={!hidden[id]}
                onClick={() => onTogglePanel(id)}
              >
                <Icon name={PANEL_ICONS[id]} />
              </button>
            </Tooltip>
          ))}
        </div>
        <ToolButton icon="settings" labelId="settings" shortcut="Ctrl+," compact={compact} testId="toolbar-settings" onClick={onSettings} />
      </div>
    </header>
  );
}
