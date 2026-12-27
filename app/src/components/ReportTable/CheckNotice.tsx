// Ce qui manque au rapport tant que le contrôle de la vidéo n'est pas fait (décision R14 du porteur) : la
// raison et « Lancer le contrôle ». En attente de son tour ou en cours, l'en-tête du rapport le dit déjà.
import type { VideoSheet } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { EmptyState } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { isStale } from "../VideoSheet/check";
import { CheckActions, useCheckText } from "../VideoSheet/SheetBanner";
import { useSheetState } from "../VideoSheet/SheetProvider";

/** Contrôle arrêté sans être allé au bout, jamais lancé, ou d'avant l'activation de règles ; `null` sinon. */
function useStopped(): { sheet: VideoSheet; indexEnded: boolean } | null {
  const s = useSheetState();
  const settings = useApp((x) => x.settings);
  const sheet = s?.latest ?? null;
  if (s === null || sheet === null) return null;
  const { type } = sheet.pass;
  return type === "off" || type === "cancelled" || type === "failed" || isStale(sheet, settings) ? { sheet, indexEnded: s.indexEnded } : null;
}

export function CheckNotice(): JSX.Element | null {
  const t = useT();
  const checkText = useCheckText();
  const stopped = useStopped();
  if (stopped === null) return null;
  const { text, led } = checkText(stopped.sheet, stopped.indexEnded);
  return (
    <div className="rp-check-notice" role="region" aria-label={t("report-check")} data-testid="report-check">
      <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
      <span className="rp-check-title">{t("report-check")}</span>
      <span className="rp-check-text">{text}</span>
      <CheckActions sheet={stopped.sheet} testId="report-check-launch" />
    </div>
  );
}

/** Rapport vide : « aucun message » n'y vaut pas « vidéo conforme » si la vidéo n'est pas contrôlée. */
export function NoMessage(): JSX.Element {
  const t = useT();
  const stopped = useStopped() !== null;
  return (
    <EmptyState led={stopped ? "info" : "ok"} title={t("report-empty")} body={t(stopped ? "report-empty-unchecked-body" : "report-empty-body")} live="status" />
  );
}
