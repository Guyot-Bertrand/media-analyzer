// Écran « Application arrêtée » : affiché après « Quitter l'application » (premier plan), à la place
// de toute l'interface ; l'hôte est arrêté, rien n'est plus demandé au moteur.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Logo } from "../TitleBar/icons";
import "./StoppedScreen.css";

export function StoppedScreen(): JSX.Element {
  const t = useT();
  return (
    <main className="stopped-screen" data-testid="stopped">
      <div className="stopped-card">
        <Logo />
        <h1 className="stopped-title">{t("stopped-title")}</h1>
        <p className="stopped-body">{t("stopped-body")}</p>
      </div>
    </main>
  );
}
