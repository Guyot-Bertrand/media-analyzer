// Écran d'accueil (Accueil.dc.html, UI.WELCOME.01), affiché sans fichier ouvert : barre de titre
// (sans fichier), ouverture d'un fichier (notre fenêtre d'ouverture, dans le navigateur comme dans
// l'application à fenêtre ; la zone sert aussi au dépôt d'un fichier quand l'hôte sait en recevoir, `Host.canDropFiles`,
// surlignée pendant le survol), extensions reconnues,
// fichiers récents (taille, chemin, date, état du fichier), formats, codecs, contrôles et vues
// disponibles (quatre blocs côte à côte, le tout sur un écran de 1366 × 768), barre d'état.
// L'ouverture en cours d'un fichier y est dite jusqu'à l'écran principal.
import { useAnyModal } from "../Dialog/modal";
import type { JSX } from "react";
import { useShortcuts } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useHost } from "../../store/context";
import type { PanelHidden } from "../../store/prefs";
import { useNarrow } from "../AppShell/AppShell";
import { shownHidden } from "../AppShell/layout";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { useOpenFlow } from "../OpenDialog/openFlow";
import { SETTINGS_SHORTCUT, useSettingsFlow } from "../SettingsDialog/settingsFlow";
import { StatusBar } from "../StatusBar/StatusBar";
import { Icon } from "../TitleBar/icons";
import { OPEN_URL_SHORTCUT, TitleBar } from "../TitleBar/TitleBar";
import { Tooltip } from "../Tooltip/Tooltip";
import { RecentList } from "./RecentList";
import "./WelcomeScreen.css";

/**
 * Rubriques du panneau « Formats et analyses disponibles » (clés `welcome-mod-*`), à tenir à jour à
 * chaque fin de jalon : ce qui n'est que reconnu ou repéré est dit tel, jamais « analysé ».
 */
const MODULES: readonly { title: string; items: readonly string[] }[] = [
  { title: "welcome-formats-containers", items: ["ts", "es", "mp4", "hls", "dash", "source"] },
  { title: "welcome-formats-codecs", items: ["video", "audio", "subtitles", "ads", "metadata"] },
  { title: "welcome-formats-checks", items: ["tr", "conformance", "timing", "declared", "manifests"] },
  { title: "welcome-formats-explore", items: ["structure", "bitrate", "syntax", "image", "report"] },
];

function OpenIcon(): JSX.Element {
  return (
    <svg className="welcome-open-icon" width="40" height="40" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10v6M9 13l3-3 3 3" />
    </svg>
  );
}

export function WelcomeScreen(): JSX.Element {
  const t = useT();
  const store = useAppStore();
  const flow = useOpenFlow();
  const canDrop = useHost().canDropFiles;
  const settings = useSettingsFlow();
  useShortcuts([{ keys: SETTINGS_SHORTCUT, run: () => settings.openSettings() }]);
  const recent = useApp((s) => s.prefs.recent);
  const prefsHidden = useApp((s) => s.prefs.hidden);
  const narrow = useNarrow();
  // Bascules des panneaux de la barre d'outils : préférences de l'écran principal.
  const hidden: PanelHidden = shownHidden(prefsHidden, null, { narrow, low: false });
  const togglePanel = (id: keyof PanelHidden): void =>
    store.getState().updatePrefs({ hidden: { ...prefsHidden, [id]: !hidden[id] } });

  // Écran inerte sous tout dialogue modal (ouverture, réglages, export : convention `Dialog/modal`).
  const modal = useAnyModal();
  return (
    <div className="welcome-screen" data-testid="welcome" inert={flow.modal || settings.open || modal}>
      <TitleBar
        compact={narrow}
        hidden={hidden}
        onTogglePanel={togglePanel}
        onOpen={() => flow.showOpenDialog()}
        onOpenUrl={() => flow.showUrlDialog()}
        onOpenRecent={(path) => flow.openRecent(path)}
        onCloseFile={() => flow.closeFile()}
        onDiagnostic={flow.exportDiagnostic}
        onSettings={() => settings.openSettings()}
        file={null}
        navigation={null}
      />
      <main className="welcome" aria-label={t("welcome-label")}>
        <div className="welcome-inner">
          <div className="welcome-start">
            <div>
              <h1 className="welcome-title">{t("welcome-title")}</h1>
              <p className="welcome-intro">{t("welcome-intro")}</p>
            </div>
            <div
              className="welcome-open"
              data-testid="welcome-drop"
              data-dragging={canDrop && flow.dragging ? "true" : undefined}
            >
              <OpenIcon />
              <div className="welcome-open-buttons">
                <Tooltip content={t("welcome-open-tip")} shortcut="Ctrl+O">
                  <button
                    type="button"
                    className="button button-primary welcome-open-button"
                    data-testid="welcome-open"
                    data-open-focus
                    onClick={() => flow.showOpenDialog()}
                  >
                    {t("welcome-open")}
                  </button>
                </Tooltip>
                <Tooltip content={t("welcome-open-url-tip")} shortcut={OPEN_URL_SHORTCUT}>
                  <button
                    type="button"
                    className="button button-secondary welcome-open-url"
                    data-testid="welcome-open-url"
                    onClick={() => flow.showUrlDialog()}
                  >
                    <Icon name="globe" size={15} />
                    {t("welcome-open-url")}
                  </button>
                </Tooltip>
              </div>
              {canDrop && (
                <span className="welcome-drop-hint" data-testid="welcome-drop-hint">
                  {t("welcome-drop-hint")}
                </span>
              )}
              <Tooltip content={t("welcome-extensions-tip")}>
                <span className="welcome-extensions mono" tabIndex={0}>
                  {t("welcome-extensions")}
                </span>
              </Tooltip>
            </div>
            {flow.opening !== null && (
              <div className="welcome-opening" role="status" data-testid="welcome-opening">
                <Led state="run" size={12} label={t(LED_LABEL_IDS.run)} />
                {t("welcome-opening", { path: flow.opening })}
              </div>
            )}
          </div>
          <section className="welcome-recent" aria-labelledby="welcome-recent-title">
            <div className="welcome-recent-head">
              <h2 id="welcome-recent-title" className="welcome-h2">
                {t("welcome-recent-title")}
              </h2>
              <span className="welcome-recent-hint">{t("welcome-recent-hint")}</span>
              <div className="welcome-spacer" />
              {recent.length > 0 && (
                <Tooltip content={t("welcome-recent-clear-tip")}>
                  <button
                    type="button"
                    className="welcome-recent-clear"
                    onClick={() => store.getState().updatePrefs({ recent: [] })}
                  >
                    {t("welcome-recent-clear")}
                  </button>
                </Tooltip>
              )}
            </div>
            {recent.length === 0 ? (
              <p className="welcome-recent-empty">{t("welcome-recent-empty")}</p>
            ) : (
              <RecentList recents={recent} onOpen={(path) => flow.openRecent(path)} />
            )}
          </section>
          <aside className="welcome-aside" aria-labelledby="welcome-formats-title">
            <h2 id="welcome-formats-title" className="welcome-h2">
              {t("welcome-formats-title")}
            </h2>
            <div className="welcome-modules">
              {MODULES.map((m) => (
                <section key={m.title} className="welcome-module">
                  <span className="welcome-module-title">{t(m.title)}</span>
                  <dl className="welcome-module-items">
                    {m.items.map((it) => (
                      <Tooltip key={it} content={t(`welcome-mod-${it}-tip`)}>
                        <div className="welcome-module-item" tabIndex={0}>
                          <dt>{t(`welcome-mod-${it}`)}</dt>
                          <dd>{t(`welcome-mod-${it}-v`)}</dd>
                        </div>
                      </Tooltip>
                    ))}
                  </dl>
                </section>
              ))}
            </div>
          </aside>
        </div>
      </main>
      <StatusBar />
    </div>
  );
}
