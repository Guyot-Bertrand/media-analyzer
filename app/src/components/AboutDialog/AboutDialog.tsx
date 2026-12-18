// Dialogue « À propos » (menu Aide) : nom de l'application et version de l'hôte (`host/info`) ;
// sans réponse de l'hôte, la version est dite inconnue (rien n'est déduit).
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { InfoDialog } from "../Dialog/InfoDialog";

export function AboutDialog({ onClose }: { onClose: () => void }): JSX.Element {
  const t = useT();
  const version = useApp((s) => s.hostInfo?.version ?? null);
  return (
    <InfoDialog title={t("about-title")} testId="about-dialog" onClose={onClose}>
      <p className="info-text">
        <span translate="no">{t("app-name")}</span> — {t("about-tagline")}
      </p>
      <p className="info-text" data-testid="about-version">
        {version === null ? (
          t("about-version-unknown")
        ) : (
          <>
            {t("about-version")} <span className="mono" translate="no">{version}</span>
          </>
        )}
      </p>
    </InfoDialog>
  );
}
