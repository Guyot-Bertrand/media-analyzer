// Mention d'un TTS (STRUCT.OPEN.02) : sur un fichier à paquets de 192 octets, les analyses de temps
// propres au TS (PCR, tampons) ne sont pas garanties. Affichée selon la seule réponse du moteur
// (`isTts`) ; partagée par l'arbre et la vue Transport.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./TtsNotice.css";

export function TtsNotice(): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t("tts-notice-tip")}>
      <div className="tts-notice" data-testid="tts-notice" tabIndex={0} role="note">
        <Led state="warn" size={11} label={t(LED_LABEL_IDS.warn)} />
        <span>{t("tts-notice")}</span>
      </div>
    </Tooltip>
  );
}
