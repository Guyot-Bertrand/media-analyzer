// Bandeau de mise à jour (revue finale, paquets 0.6) : après une mise à jour du paquet, l'instance
// encore en marche (ancienne version) sert déjà la nouvelle interface. Quand la version du pont
// (`Host.info`) diffère de celle de l'interface construite (`__APP_VERSION__`), un bandeau
// persistant demande de redémarrer : au premier plan, il propose « Quitter l'application » ; en
// service, il donne la commande de redémarrage. En développement (`dev`, mock) : rien.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useQuit } from "../../store/context";
import { Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./UpdateBanner.css";

/** Commande de redémarrage du service de session. */
export const RESTART_COMMAND = "systemctl --user restart media-analyzer";

export function UpdateBanner({ appVersion = __APP_VERSION__ }: { appVersion?: string }): JSX.Element | null {
  const t = useT();
  const quit = useQuit();
  const info = useApp((s) => s.hostInfo);
  if (info === null || info.mode === "dev" || info.mode === "window" || info.version === appVersion) return null;
  return (
    <div className="ub" role="region" aria-label={t("update-banner")} data-testid="update-banner" data-mode={info.mode}>
      <Led state="warn" size={12} label={t("led-warn")} />
      <span className="ub-text" role="status">
        {t("update-banner-text")}
      </span>
      {info.mode === "foreground" ? (
        <Tooltip content={t("menu-file-quit-tip")}>
          <button type="button" className="ub-button" data-testid="update-quit" onClick={quit}>
            {t("menu-file-quit")}
          </button>
        </Tooltip>
      ) : (
        <span className="ub-hint" data-testid="update-serve-hint">
          {t("update-banner-serve")} <code className="ub-command">{RESTART_COMMAND}</code>
        </span>
      )}
    </div>
  );
}
